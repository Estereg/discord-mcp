import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import {
  AUDIO_DIR,
  VIDEO_DIR,
  DOWNLOAD_DIR,
  DISCORD_EVENTS,
  DISCORD_INBOX,
  DISCORD_OUTBOX,
  EVENT_WAITERS,
  GATEWAY_STATE,
  MAX_EVENTS,
  MAX_INBOX,
  OUTBOX_WAITERS,
  RPC_PENDING,
  RPC_QUEUE,
  RPC_WAITERS,
  SECURITY_HEADERS,
  SSE_CLIENTS,
  HttpError,
  callDiscordRpc,
  ensureDir,
  execCmd,
  ingestGatewayEvent,
  isSnowflake,
  notifyWaiters,
  parseBody,
  recordPluginPoll,
  sendJson,
  validatePathInside,
  waitForQueue,
} from "../state.mjs";
import { analyzeAudioWaveform } from "./media.mjs";

const ALLOWED_UPLOAD_DIRS = [
  AUDIO_DIR,
  VIDEO_DIR,
  DOWNLOAD_DIR,
  path.join(os.homedir(), "Descargas"),
  path.join(os.homedir(), "Imágenes"),
  path.join(os.homedir(), "Documentos"),
  path.join(os.homedir(), "Vídeos"),
  path.join(os.homedir(), "Música"),
  path.join(os.homedir(), "Descargas/sunbird-orca"),
];

const SPECIAL_RPC_METHODS = new Set([
  "SQL",
  "ONLINE_FRIENDS",
  "FAVORITE_GIFS",
  "HOST_INFO",
  "CURRENT_PLACE",
  "TOAST",
  "NOTIFY",
  "CLIPBOARD_COPY",
  "OPEN_URL",
  "INSERT_COMPOSER",
  "MARK_READ",
  "GAME_ACTIVITY",
  "ACCOUNT_SWITCH",
  "VOICE",
  "THEMES",
  "APPLY_THEME",
  "THEME_CSS",
  "CLEAR_THEME",
  "FONTS",
  "SET_FONTS",
  "TWEAK_TAKE",
  "TWEAK_CLEAR",
  "FIND_MESSAGE",
]);

function guessMime(filename) {
  const ext = path.extname(filename).toLowerCase();
  const map = {
    ".png": "image/png",
    ".jpg": "image/jpeg",
    ".jpeg": "image/jpeg",
    ".gif": "image/gif",
    ".webp": "image/webp",
    ".mp4": "video/mp4",
    ".webm": "video/webm",
    ".mov": "video/quicktime",
    ".mp3": "audio/mpeg",
    ".wav": "audio/wav",
    ".ogg": "audio/ogg",
    ".opus": "audio/opus",
    ".flac": "audio/flac",
    ".pdf": "application/pdf",
    ".txt": "text/plain; charset=utf-8",
    ".json": "application/json",
    ".zip": "application/zip",
  };
  return map[ext] || "application/octet-stream";
}

function safeJsonParse(str, fallback = null) {
  try {
    return typeof str === "string" ? JSON.parse(str) : str;
  } catch {
    return fallback;
  }
}

async function uploadToDiscordGcs(channelId, filename, fileBytes, contentType) {
  const presign = await callDiscordRpc("POST", `/channels/${channelId}/attachments`, {
    files: [{ filename, file_size: fileBytes.length, id: "0" }],
  });
  if (!presign.ok || presign.status >= 400) {
    throw new HttpError(presign.status || 502, `Attachment presign failed: ${presign.body || presign.error}`);
  }
  const parsed = safeJsonParse(presign.body, {});
  const slot = parsed?.attachments?.[0];
  if (!slot?.upload_url || !slot?.upload_filename) {
    throw new HttpError(502, "Discord returned incomplete attachment upload slot");
  }
  const u = new URL(slot.upload_url);
  if (
    u.protocol !== "https:" ||
    !/^(discord-attachments-uploads-[a-z0-9-]+\.storage\.googleapis\.com|storage\.googleapis\.com)$/.test(u.hostname)
  ) {
    throw new HttpError(502, `Refused unexpected upload host: ${u.hostname}`);
  }
  const putRes = await fetch(slot.upload_url, {
    method: "PUT",
    headers: { "Content-Type": contentType },
    body: fileBytes,
    redirect: "error",
  });
  if (!putRes.ok) {
    throw new HttpError(502, `GCS upload failed with HTTP ${putRes.status}`);
  }
  return slot.upload_filename;
}

export function formatMessageRecord(m) {
  return {
    id: m.id,
    channel_id: m.channel_id,
    type: m.type,
    flags: m.flags || 0,
    timestamp: m.timestamp,
    edited_timestamp: m.edited_timestamp || null,
    pinned: Boolean(m.pinned),
    author: m.author
      ? { id: m.author.id, username: m.author.username, global_name: m.author.global_name || null, bot: Boolean(m.author.bot) }
      : null,
    content: m.content || "",
    stickers: (m.sticker_items || []).map((s) => ({ id: s.id, name: s.name, format_type: s.format_type })),
    attachments: (m.attachments || []).map((a) => ({
      id: a.id,
      filename: a.filename,
      content_type: a.content_type || null,
      size: a.size,
      url: a.url,
      duration_secs: a.duration_secs ?? null,
      waveform: a.waveform ?? null,
    })),
    embeds: (m.embeds || []).map((e) => ({
      type: e.type,
      title: e.title || null,
      description: e.description || null,
      url: e.url || null,
      provider: e.provider?.name || null,
    })),
    reactions: (m.reactions || []).map((r) => ({
      emoji: r.emoji?.id ? `${r.emoji.name}:${r.emoji.id}` : r.emoji?.name,
      count: r.count,
      me: Boolean(r.me),
    })),
    poll: m.poll
      ? {
          question: m.poll.question?.text,
          answers: (m.poll.answers || []).map((a) => ({ id: a.answer_id, text: a.poll_media?.text })),
          expiry: m.poll.expiry,
          results: m.poll.results || null,
        }
      : null,
    referenced_message: m.referenced_message
      ? { id: m.referenced_message.id, author: m.referenced_message.author?.username, content: m.referenced_message.content || "" }
      : null,
    message_snapshots: m.message_snapshots || [],
  };
}

function buildSearchQuery(searchParams) {
  const allowed = [
    "content", "author_id", "mentions", "has", "max_id", "min_id",
    "channel_id", "pinned", "sort_by", "sort_order", "offset", "include_nsfw",
    "author_type", "link_hostname", "embed_provider", "embed_type", "attachment_extension",
    "attachment_filename",
  ];
  const qs = new URLSearchParams();
  for (const [k, v] of searchParams.entries()) {
    if (allowed.includes(k) && v !== "") qs.append(k, v);
  }
  return qs.toString();
}

export async function handleDiscordRoute(req, res, url) {
  const { pathname, searchParams } = url;
  let m;

  // --- Capabilities, Live State, Voice States ---
  if (pathname === "/discord/capabilities" && req.method === "GET") {
    const v = GATEWAY_STATE.plugin.version || "unknown";
    const isV1 = /^1\./.test(v);
    return sendJson(res, 200, {
      ok: true,
      pluginVersion: v,
      pluginConnected: GATEWAY_STATE.plugin.lastPollAt !== null && Date.now() - GATEWAY_STATE.plugin.lastPollAt < 20000,
      capabilities: {
        rest: true,
        sqlCache: true,
        sqlBlobBase64: isV1,
        gatewayEvents: true,
        gatewayFullJson: isV1,
        gatewayEventTypes: isV1 ? 52 : 8,
        sseStream: true,
        gcsFileUpload: true,
        voiceMessages: true,
        attachmentDownload: true,
        onlineFriends: true,
        favoriteGifs: true,
        nativeUiToastNotifyCopy: isV1,
        nativeContextMenus: isV1,
        nativeAppearanceThemesFonts: isV1,
        nativeMarkRead: isV1,
        nativeGameActivity: isV1,
        nativeTweaks: isV1,
        nativeFindMessage: isV1,
        nativeClientVoiceToggle: /^1\.[1-9]/.test(v),
        nativeAccountSwitch: /^1\.[1-9]/.test(v),
      },
    });
  }

  if (pathname === "/discord/state" && req.method === "GET") {
    return sendJson(res, 200, {
      ok: true,
      plugin: GATEWAY_STATE.plugin,
      eventCounts: GATEWAY_STATE.eventCounts,
      voiceStates: Array.from(GATEWAY_STATE.voiceStates.values()),
      activeCalls: Array.from(GATEWAY_STATE.activeCalls.values()),
      presenceCount: GATEWAY_STATE.presence.size,
      typingCount: GATEWAY_STATE.typing.size,
    });
  }

  if (pathname === "/discord/voice-states" && req.method === "GET") {
    const guildFilter = searchParams.get("guild");
    const userFilter = searchParams.get("user");
    let list = Array.from(GATEWAY_STATE.voiceStates.values());
    if (guildFilter) list = list.filter((v) => v.guild_id === guildFilter);
    if (userFilter) list = list.filter((v) => v.user_id === userFilter);
    return sendJson(res, 200, { ok: true, voiceStates: list });
  }

  // --- Inbox (Discord -> Orca context menu / `/orca here`) ---
  if (pathname === "/discord/inbox" && req.method === "POST") {
    const body = await parseBody(req);
    const item = { id: crypto.randomUUID(), ...body, receivedAt: Date.now() };
    DISCORD_INBOX.push(item);
    if (DISCORD_INBOX.length > MAX_INBOX) DISCORD_INBOX.splice(0, DISCORD_INBOX.length - MAX_INBOX);
    return sendJson(res, 200, { ok: true, item });
  }
  if (pathname === "/discord/inbox" && req.method === "GET") {
    const limit = Math.min(Number(searchParams.get("limit") || 50), MAX_INBOX);
    return sendJson(res, 200, { ok: true, items: DISCORD_INBOX.slice(-limit) });
  }
  if (pathname === "/discord/inbox" && req.method === "DELETE") {
    const count = DISCORD_INBOX.length;
    DISCORD_INBOX.length = 0;
    return sendJson(res, 200, { ok: true, cleared: count });
  }

  // --- Outbox (Orca -> Discord) ---
  if (pathname === "/discord/outbox" && req.method === "POST") {
    const body = await parseBody(req);
    const recipient = String(body.recipient || "").trim();
    const channelId = String(body.channel_id || "").trim();
    const content = String(body.content || "").trim();
    if ((!recipient && !channelId) || !content) {
      throw new HttpError(400, "Missing recipient/channel_id or content");
    }
    const item = { id: crypto.randomUUID(), recipient, channel_id: channelId, content, createdAt: Date.now() };
    DISCORD_OUTBOX.push(item);
    notifyWaiters(OUTBOX_WAITERS);
    return sendJson(res, 200, { ok: true, queued: item });
  }

  if (pathname === "/discord/outbox" && req.method === "GET") {
    recordPluginPoll(req);
    const waitMs = Math.min(Number(searchParams.get("wait") || 0), 30000);
    await waitForQueue(DISCORD_OUTBOX, OUTBOX_WAITERS, waitMs);
    const items = DISCORD_OUTBOX.splice(0, DISCORD_OUTBOX.length);
    return sendJson(res, 200, { ok: true, items });
  }

  // --- Generic RPC Queue & Polling ---
  if (pathname === "/discord/rpc" && req.method === "POST") {
    const body = await parseBody(req);
    const method = String(body.method || "GET").toUpperCase();
    const apiPath = String(body.path || "").trim();
    const isSpecial = SPECIAL_RPC_METHODS.has(method);
    if (!isSpecial && !apiPath.startsWith("/")) {
      throw new HttpError(400, "path must start with /");
    }
    if (!isSpecial && !["GET", "POST", "PUT", "PATCH", "DELETE"].includes(method)) {
      throw new HttpError(400, `Unsupported method: ${method}`);
    }
    const rpcResult = await callDiscordRpc(method, isSpecial ? (apiPath || "_") : apiPath, body.body ?? null, body.timeoutMs);
    return sendJson(res, 200, { ok: true, result: rpcResult });
  }

  if (pathname === "/discord/rpc" && req.method === "GET") {
    recordPluginPoll(req);
    const waitMs = Math.min(Number(searchParams.get("wait") || 0), 30000);
    await waitForQueue(RPC_QUEUE, RPC_WAITERS, waitMs);
    const items = RPC_QUEUE.splice(0, RPC_QUEUE.length);
    return sendJson(res, 200, { ok: true, items });
  }

  const rpcResultMatch = pathname.match(/^\/discord\/rpc\/([^/]+)\/result$/);
  if (rpcResultMatch && req.method === "POST") {
    const id = decodeURIComponent(rpcResultMatch[1]);
    const body = await parseBody(req);
    const pending = RPC_PENDING.get(id);
    if (pending) {
      clearTimeout(pending.timer);
      RPC_PENDING.delete(id);
      if (body && body.ok === false) GATEWAY_STATE.plugin.totalRpcErrors += 1;
      pending.resolve(body);
    }
    return sendJson(res, 200, { ok: true });
  }

  // --- Gateway Events (POST ingest, GET long-poll, GET SSE stream) ---
  if (pathname === "/discord/events" && req.method === "POST") {
    const body = await parseBody(req);
    const entry = ingestGatewayEvent(body);
    return sendJson(res, 200, { ok: true, seq: entry.seq });
  }

  if (pathname === "/discord/events/stream" && req.method === "GET") {
    const evParam = searchParams.get("event");
    const filter = evParam ? new Set(evParam.split(",").map((s) => s.trim()).filter(Boolean)) : null;
    res.writeHead(200, {
      ...SECURITY_HEADERS,
      "Content-Type": "text/event-stream; charset=utf-8",
      "Connection": "keep-alive",
      "X-Accel-Buffering": "no",
    });
    res.write("retry: 2000\n: connected\n\n");
    const client = { res, filter };
    SSE_CLIENTS.add(client);
    const keepalive = setInterval(() => {
      if (res.writableEnded || res.destroyed) {
        clearInterval(keepalive);
        SSE_CLIENTS.delete(client);
        return;
      }
      try { res.write(": keepalive\n\n"); } catch {}
    }, 15000);
    req.on("close", () => {
      clearInterval(keepalive);
      SSE_CLIENTS.delete(client);
    });
    return true;
  }

  if (pathname === "/discord/events" && req.method === "GET") {
    const since = Number(searchParams.get("since") || 0);
    const sinceSeq = Number(searchParams.get("since_seq") || 0);
    const waitMs = Math.min(Number(searchParams.get("wait") || 0), 30000);
    const limit = Math.min(Number(searchParams.get("limit") || 50), MAX_EVENTS);
    const evParam = searchParams.get("event");
    const evFilter = evParam ? new Set(evParam.split(",").map((s) => s.trim()).filter(Boolean)) : null;
    const select = () => {
      let arr = DISCORD_EVENTS;
      if (sinceSeq > 0) arr = arr.filter((e) => e.seq > sinceSeq);
      else if (since > 0) arr = arr.filter((e) => e.receivedAt > since);
      if (evFilter) arr = arr.filter((e) => evFilter.has(e.event));
      return arr;
    };
    let filtered = select();
    if (filtered.length === 0 && waitMs > 0) {
      await new Promise((resolve) => {
        const timer = setTimeout(() => {
          const idx = EVENT_WAITERS.indexOf(onNotify);
          if (idx >= 0) EVENT_WAITERS.splice(idx, 1);
          resolve();
        }, waitMs);
        function onNotify() {
          clearTimeout(timer);
          resolve();
        }
        EVENT_WAITERS.push(onNotify);
      });
      filtered = select();
    }
    return sendJson(res, 200, { ok: true, events: filtered.slice(-limit) });
  }

  // --- SQLite Cache ---
  if (pathname === "/discord/sql" && req.method === "POST") {
    const body = await parseBody(req);
    const query = String(body.query || "").trim();
    if (!query) throw new HttpError(400, "Missing query");
    const result = await callDiscordRpc("SQL", query, Array.isArray(body.args) ? body.args : []);
    return sendJson(res, 200, { ok: true, result });
  }
  if (pathname === "/discord/sql/tables" && req.method === "GET") {
    const result = await callDiscordRpc("SQL", "SELECT name FROM sqlite_master WHERE type='table' ORDER BY name", []);
    return sendJson(res, 200, { ok: true, result });
  }
  if ((m = pathname.match(/^\/discord\/cache\/find-message\/(\d+)$/)) && req.method === "GET") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("FIND_MESSAGE", m[1]) });
  }
  if (pathname === "/discord/cache/stats" && req.method === "GET") {
    const t = await callDiscordRpc("SQL", "SELECT name FROM sqlite_master WHERE type='table' ORDER BY name", []);
    if (!t.ok) return sendJson(res, 502, { ok: false, error: t.error });
    const tables = (t.rows || []).map((r) => String(r[0])).filter((n) => /^[a-z0-9_]+$/i.test(n) && !n.startsWith("sqlite_"));
    const stats = {};
    for (const tbl of tables) {
      const c = await callDiscordRpc("SQL", `SELECT count(*) FROM ${tbl}`, []);
      if (c.ok && c.rows?.[0]) stats[tbl] = Number(c.rows[0][0]);
    }
    return sendJson(res, 200, { ok: true, tables: stats });
  }
  if (pathname === "/discord/cache/users" && req.method === "GET") {
    const q = String(searchParams.get("q") || "").trim().toLowerCase();
    const limit = Math.max(1, Math.min(Number(searchParams.get("limit") || 20), 100));
    const sql = q
      ? `SELECT k, hex(v) FROM users WHERE lower(cast(v as text)) LIKE ? LIMIT ${limit}`
      : `SELECT k, hex(v) FROM users LIMIT ${limit}`;
    const r = await callDiscordRpc("SQL", sql, q ? [`%${q}%`] : []);
    if (!r.ok) return sendJson(res, 502, { ok: false, error: r.error });
    const users = (r.rows || []).map(([k, h]) => {
      try {
        return JSON.parse(Buffer.from(String(h), "hex").toString("utf8"));
      } catch {
        return { id: String(k).replace(/^0+/, "") };
      }
    });
    return sendJson(res, 200, { ok: true, count: users.length, users });
  }
  if (pathname === "/discord/cache/drafts" && req.method === "GET") {
    const limit = Math.max(1, Math.min(Number(searchParams.get("limit") || 50), 200));
    const r = await callDiscordRpc("SQL", `SELECT k, hex(v) FROM drafts LIMIT ${limit}`, []);
    if (!r.ok) return sendJson(res, 502, { ok: false, error: r.error });
    const drafts = (r.rows || []).map(([k, h]) => ({
      key: String(k),
      value: safeJsonParse(Buffer.from(String(h), "hex").toString("utf8"), null),
    }));
    return sendJson(res, 200, { ok: true, count: drafts.length, drafts });
  }
  if (pathname === "/discord/cache/read-states" && req.method === "GET") {
    const limit = Math.max(1, Math.min(Number(searchParams.get("limit") || 50), 200));
    const r = await callDiscordRpc("SQL", `SELECT k, hex(v) FROM read_states LIMIT ${limit}`, []);
    if (!r.ok) return sendJson(res, 502, { ok: false, error: r.error });
    const items = (r.rows || []).map(([k, h]) => ({
      key: String(k),
      value: safeJsonParse(Buffer.from(String(h), "hex").toString("utf8"), null),
    }));
    return sendJson(res, 200, { ok: true, count: items.length, items });
  }

  // --- Native Sunbird Host / UI / Appearance / Tweaks ---
  if (pathname === "/discord/host-info" && req.method === "GET") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("HOST_INFO", "_") });
  }
  if (pathname === "/discord/current-place" && req.method === "GET") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("CURRENT_PLACE", "_") });
  }
  if (pathname === "/discord/ui/toast" && req.method === "POST") {
    const body = await parseBody(req);
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("TOAST", "_", String(body.text || "")) });
  }
  if (pathname === "/discord/ui/notify" && req.method === "POST") {
    const body = await parseBody(req);
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("NOTIFY", "_", body) });
  }
  if (pathname === "/discord/ui/copy" && req.method === "POST") {
    const body = await parseBody(req);
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("CLIPBOARD_COPY", "_", String(body.text || "")) });
  }
  if (pathname === "/discord/ui/open-url" && req.method === "POST") {
    const body = await parseBody(req);
    const targetUrl = String(body.url || "");
    if (!/^https?:\/\//i.test(targetUrl)) throw new HttpError(400, "URL must start with http:// or https://");
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("OPEN_URL", "_", targetUrl) });
  }
  if (pathname === "/discord/ui/insert-composer" && req.method === "POST") {
    const body = await parseBody(req);
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("INSERT_COMPOSER", "_", String(body.text || "")) });
  }
  if (pathname === "/discord/ui/mark-read" && req.method === "POST") {
    const body = await parseBody(req);
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("MARK_READ", "_", Array.isArray(body.guilds) ? body.guilds : []) });
  }
  if (pathname === "/discord/ui/game-activity" && req.method === "POST") {
    const body = await parseBody(req);
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GAME_ACTIVITY", "_", Boolean(body.shown)) });
  }
  if (pathname === "/discord/ui/account-switch" && req.method === "POST") {
    const body = await parseBody(req);
    const key = String(body.key || "").trim();
    if (!key) throw new HttpError(400, "Missing key");
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("ACCOUNT_SWITCH", key, Boolean(body.on)) });
  }
  if (pathname === "/discord/ui/voice" && req.method === "POST") {
    const body = await parseBody(req);
    const action = String(body.action || "").trim();
    if (!["toggle-mute", "toggle-deafen", "leave"].includes(action)) {
      throw new HttpError(400, "action must be toggle-mute|toggle-deafen|leave");
    }
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("VOICE", action) });
  }
  if (pathname === "/discord/appearance/themes" && req.method === "GET") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("THEMES", "_") });
  }
  if (pathname === "/discord/appearance/theme" && req.method === "POST") {
    const body = await parseBody(req);
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("APPLY_THEME", "_", String(body.file || "")) });
  }
  if (pathname === "/discord/appearance/css" && req.method === "POST") {
    const body = await parseBody(req);
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("THEME_CSS", "_", String(body.css || "")) });
  }
  if (pathname === "/discord/appearance/theme" && req.method === "DELETE") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("CLEAR_THEME", "_") });
  }
  if (pathname === "/discord/appearance/fonts" && req.method === "GET") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("FONTS", "_") });
  }
  if (pathname === "/discord/appearance/fonts" && req.method === "POST") {
    const body = await parseBody(req);
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("SET_FONTS", "_", { main: String(body.main || ""), mono: String(body.mono || "") }) });
  }
  if (pathname === "/discord/tweaks/take" && req.method === "POST") {
    const body = await parseBody(req);
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("TWEAK_TAKE", "_", String(body.name || "")) });
  }
  if (pathname === "/discord/tweaks" && req.method === "DELETE") {
    const name = searchParams.get("name");
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("TWEAK_CLEAR", "_", name || null) });
  }

  // --- Users, Relationships, DMs, Settings, Connections ---
  if (pathname === "/discord/me" && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", "/users/@me") });
  if (pathname === "/discord/relationships" && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", "/users/@me/relationships") });
  if (pathname === "/discord/relationships" && req.method === "POST") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", "/users/@me/relationships", await parseBody(req)) });
  if (pathname === "/discord/online-friends" && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("ONLINE_FRIENDS", "_") });
  if (pathname === "/discord/favorite-gifs" && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("FAVORITE_GIFS", "_") });
  if (pathname === "/discord/connections" && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", "/users/@me/connections") });
  if (pathname === "/discord/mentions" && req.method === "GET") {
    const limit = Math.max(1, Math.min(Number(searchParams.get("limit") || 25), 100));
    const qs = new URLSearchParams({ limit: String(limit) });
    for (const k of ["roles", "everyone", "guild_id", "before"]) if (searchParams.get(k)) qs.set(k, searchParams.get(k));
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/users/@me/mentions?${qs}`) });
  }
  if (pathname === "/discord/billing/subscriptions" && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", "/users/@me/billing/subscriptions") });
  if (pathname === "/discord/premium/subscriptions" && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", "/users/@me/guilds/premium/subscriptions") });
  if (pathname === "/discord/oauth2/tokens" && req.method === "GET") {
    const r = await callDiscordRpc("GET", "/oauth2/tokens");
    if (r.ok && r.status === 200 && typeof r.body === "string") {
      const list = safeJsonParse(r.body, []);
      if (Array.isArray(list)) {
        const redacted = list.map((item) => {
          const copy = { ...item };
          for (const k of Object.keys(copy)) if (/token|secret/i.test(k)) copy[k] = "<REDACTED>";
          return copy;
        });
        return sendJson(res, 200, { ok: true, result: { ...r, body: JSON.stringify(redacted) } });
      }
    }
    return sendJson(res, 200, { ok: true, result: r });
  }
  if (pathname === "/discord/sticker-packs" && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", "/sticker-packs") });
  if ((m = pathname.match(/^\/discord\/stickers\/(\d+)$/)) && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/stickers/${m[1]}`) });
  if (pathname === "/discord/gifs/search" && req.method === "GET") {
    const q = String(searchParams.get("q") || "").trim();
    if (!q) throw new HttpError(400, "Missing q");
    const limit = Math.max(20, Math.min(Number(searchParams.get("limit") || 20), 50));
    const fmt = searchParams.get("media_format") || "mp4";
    const qs = new URLSearchParams({ q, media_format: fmt, limit: String(limit) });
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/gifs/search?${qs}`) });
  }
  if (pathname === "/discord/gifs/trending" && req.method === "GET") {
    const fmt = searchParams.get("media_format") || "mp4";
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/gifs/trending?media_format=${encodeURIComponent(fmt)}`) });
  }
  if (pathname === "/discord/voice/regions" && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", "/voice/regions") });
  if (pathname === "/discord/read-states/ack-bulk" && req.method === "POST") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", "/read-states/ack-bulk", await parseBody(req)) });
  if (pathname === "/discord/affinities/users" && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", "/users/@me/affinities/users") });
  if (pathname === "/discord/affinities/guilds" && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", "/users/@me/affinities/guilds") });
  if (pathname === "/discord/soundboard-default-sounds" && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", "/soundboard-default-sounds") });
  if (pathname === "/discord/guilds" && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", "/users/@me/guilds") });
  if (pathname === "/discord/dms" && req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", "/users/@me/channels") });
  if (pathname === "/discord/dms" && req.method === "POST") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", "/users/@me/channels", await parseBody(req)) });

  if ((m = pathname.match(/^\/discord\/users\/(\d+)$/)) && req.method === "GET") {
    let r = await callDiscordRpc("GET", `/users/${m[1]}`);
    if (r && r.status === 403) {
      const prof = await callDiscordRpc("GET", `/users/${m[1]}/profile`);
      if (prof && prof.status === 200) {
        const parsed = safeJsonParse(prof.body, {});
        if (parsed?.user) {
          r = { ok: true, status: 200, body: JSON.stringify(parsed.user) };
        }
      }
    }
    return sendJson(res, 200, { ok: true, result: r });
  }
  if ((m = pathname.match(/^\/discord\/users\/(\d+)\/profile$/)) && req.method === "GET") {
    const gid = searchParams.get("guild_id");
    const qs = gid && isSnowflake(gid) ? `?guild_id=${gid}&with_mutual_guilds=true&with_mutual_friends=true` : "?with_mutual_guilds=true&with_mutual_friends=true";
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/users/${m[1]}/profile${qs}`) });
  }
  if ((m = pathname.match(/^\/discord\/users\/@me\/notes\/(\d+)$/)) && req.method === "PUT") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("PUT", `/users/@me/notes/${m[1]}`, await parseBody(req)) });
  }
  if ((m = pathname.match(/^\/discord\/relationships\/(\d+)$/)) && (req.method === "PUT" || req.method === "DELETE")) {
    const body = req.method === "PUT" ? await parseBody(req) : null;
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc(req.method, `/users/@me/relationships/${m[1]}`, body) });
  }
  if ((m = pathname.match(/^\/discord\/users\/@me\/guilds\/(\d+)\/settings$/)) && req.method === "PATCH") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("PATCH", `/users/@me/guilds/${m[1]}/settings`, await parseBody(req)) });
  }
  if ((m = pathname.match(/^\/discord\/settings-proto\/([12])$/)) && req.method === "GET") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/users/@me/settings-proto/${m[1]}`) });
  }

  // --- Attachment Download (SSRF-hardened to Discord CDN) ---
  if (pathname === "/discord/download-attachment" && req.method === "POST") {
    const body = await parseBody(req);
    const targetUrl = String(body.url || "").trim();
    const u = new URL(targetUrl);
    if (u.protocol !== "https:" || !/^(cdn\.discordapp\.com|media\.discordapp\.net)$/.test(u.hostname)) {
      throw new HttpError(400, "Only https://cdn.discordapp.com and https://media.discordapp.net URLs are allowed");
    }
    const resp = await fetch(targetUrl, { redirect: "error" });
    if (!resp.ok) throw new HttpError(502, `Download failed: HTTP ${resp.status}`);
    const arrBuf = await resp.arrayBuffer();
    if (arrBuf.byteLength > 25 * 1024 * 1024) throw new HttpError(413, "Attachment exceeds 25 MB limit");
    const baseName = path.basename(u.pathname).replace(/[^A-Za-z0-9._-]/g, "_") || "attachment.bin";
    const outFile = path.join(ensureDir(DOWNLOAD_DIR), `${Date.now()}-${baseName}`);
    fs.writeFileSync(outFile, Buffer.from(arrBuf));
    return sendJson(res, 200, { ok: true, file: outFile, bytes: arrBuf.byteLength, contentType: resp.headers.get("content-type") });
  }

  // --- Guild Routes ---
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)$/)) && req.method === "GET") {
    const wc = searchParams.get("with_counts") === "false" ? "" : "?with_counts=true";
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/guilds/${m[1]}${wc}`) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)$/)) && req.method === "PATCH") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("PATCH", `/guilds/${m[1]}`, await parseBody(req)) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/members\/@me$/)) && req.method === "PATCH") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("PATCH", `/guilds/${m[1]}/members/@me`, await parseBody(req)) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/roles$/)) && req.method === "PATCH") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("PATCH", `/guilds/${m[1]}/roles`, await parseBody(req)) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/(preview|channels|roles|emojis|stickers|soundboard-sounds|bans|invites|audit-log|audit-logs|regions|vanity-url|webhooks|integrations|templates|prune|welcome-screen|onboarding|widget|application-command-index)$/)) && req.method === "GET") {
    const qs = searchParams.toString();
    const sub = m[2] === "audit-log" ? "audit-logs" : m[2];
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/guilds/${m[1]}/${sub}${qs ? `?${qs}` : ""}`) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/auto-moderation\/rules$/)) && (req.method === "GET" || req.method === "POST")) {
    const body = req.method === "POST" ? await parseBody(req) : null;
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc(req.method, `/guilds/${m[1]}/auto-moderation/rules`, body) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/auto-moderation\/rules\/(\d+)$/)) && (req.method === "PATCH" || req.method === "DELETE")) {
    const body = req.method === "PATCH" ? await parseBody(req) : null;
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc(req.method, `/guilds/${m[1]}/auto-moderation/rules/${m[2]}`, body) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/threads\/active$/)) && req.method === "GET") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/guilds/${m[1]}/threads/active`) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/channels$/)) && req.method === "POST") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", `/guilds/${m[1]}/channels`, await parseBody(req)) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/roles$/)) && req.method === "POST") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", `/guilds/${m[1]}/roles`, await parseBody(req)) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/roles\/(\d+)$/)) && (req.method === "PATCH" || req.method === "DELETE")) {
    const body = req.method === "PATCH" ? await parseBody(req) : null;
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc(req.method, `/guilds/${m[1]}/roles/${m[2]}`, body) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/emojis\/(\d+)$/)) && req.method === "DELETE") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("DELETE", `/guilds/${m[1]}/emojis/${m[2]}`) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/scheduled-events$/)) && (req.method === "GET" || req.method === "POST")) {
    const body = req.method === "POST" ? await parseBody(req) : null;
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc(req.method, `/guilds/${m[1]}/scheduled-events`, body) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/scheduled-events\/(\d+)$/)) && (req.method === "PATCH" || req.method === "DELETE")) {
    const body = req.method === "PATCH" ? await parseBody(req) : null;
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc(req.method, `/guilds/${m[1]}/scheduled-events/${m[2]}`, body) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/scheduled-events\/(\d+)\/users$/)) && req.method === "GET") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/guilds/${m[1]}/scheduled-events/${m[2]}/users`) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/search$/)) && req.method === "GET") {
    const qs = buildSearchQuery(searchParams);
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/guilds/${m[1]}/messages/search${qs ? `?${qs}` : ""}`) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/members-search$/)) && req.method === "POST") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", `/guilds/${m[1]}/members-search`, await parseBody(req)) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/members\/(\d+)$/))) {
    if (req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/guilds/${m[1]}/members/${m[2]}`) });
    if (req.method === "PATCH") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("PATCH", `/guilds/${m[1]}/members/${m[2]}`, await parseBody(req)) });
    if (req.method === "DELETE") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("DELETE", `/guilds/${m[1]}/members/${m[2]}`) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/members\/(\d+)\/roles\/(\d+)$/)) && (req.method === "PUT" || req.method === "DELETE")) {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc(req.method, `/guilds/${m[1]}/members/${m[2]}/roles/${m[3]}`) });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/bans\/(\d+)$/)) && (req.method === "GET" || req.method === "PUT" || req.method === "DELETE")) {
    const body = req.method === "PUT" ? await parseBody(req) : null;
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc(req.method, `/guilds/${m[1]}/bans/${m[2]}`, body) });
  }
  if ((m = pathname.match(/^\/discord\/webhooks\/(\d+)$/)) && (req.method === "PATCH" || req.method === "DELETE")) {
    const body = req.method === "PATCH" ? await parseBody(req) : null;
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc(req.method, `/webhooks/${m[1]}`, body) });
  }
  if ((m = pathname.match(/^\/discord\/forums\/(\d+)\/post$/)) && req.method === "POST") {
    const body = await parseBody(req);
    const name = String(body.name || "").trim();
    const content = String(body.content || "").trim();
    if (!name || !content) throw new HttpError(400, "Missing name or content");
    return sendJson(res, 200, {
      ok: true,
      result: await callDiscordRpc("POST", `/channels/${m[1]}/threads`, {
        name,
        message: { content },
        ...(Array.isArray(body.applied_tags) ? { applied_tags: body.applied_tags } : {}),
        auto_archive_duration: Number(body.auto_archive_duration || 1440),
      }),
    });
  }
  if ((m = pathname.match(/^\/discord\/guilds\/(\d+)\/voice-states\/(@me|\d+)$/)) && req.method === "GET") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/guilds/${m[1]}/voice-states/${m[2]}`) });
  }

  // --- Channel, Thread, Forum, Invite, Webhook, Call, Voice Status ---
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)$/))) {
    if (req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/channels/${m[1]}`) });
    if (req.method === "PATCH") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("PATCH", `/channels/${m[1]}`, await parseBody(req)) });
    if (req.method === "DELETE") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("DELETE", `/channels/${m[1]}`) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/(invites|webhooks|thread-members|application-command-index)$/)) && req.method === "GET") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/channels/${m[1]}/${m[2]}`) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/(invites|webhooks|followers|threads)$/)) && req.method === "POST") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", `/channels/${m[1]}/${m[2]}`, await parseBody(req)) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/threads\/archived\/(public|private)$/)) && req.method === "GET") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/channels/${m[1]}/threads/archived/${m[2]}`) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/threads\/search$/)) && req.method === "GET") {
    const qs = new URLSearchParams();
    qs.set("archived", searchParams.get("archived") === "true" ? "true" : "false");
    if (searchParams.get("name")) qs.set("name", searchParams.get("name"));
    if (searchParams.get("limit")) qs.set("limit", String(Math.min(Number(searchParams.get("limit")), 50)));
    if (searchParams.get("offset")) qs.set("offset", String(Math.max(0, Number(searchParams.get("offset")))));
    if (searchParams.get("sort_by")) qs.set("sort_by", searchParams.get("sort_by"));
    if (searchParams.get("sort_order")) qs.set("sort_order", searchParams.get("sort_order"));
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/channels/${m[1]}/threads/search?${qs.toString()}`) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/thread-members\/(@me|\d+)$/)) && (req.method === "PUT" || req.method === "DELETE")) {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc(req.method, `/channels/${m[1]}/thread-members/${m[2]}`) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/permissions\/(\d+)$/)) && (req.method === "PUT" || req.method === "DELETE")) {
    const body = req.method === "PUT" ? await parseBody(req) : null;
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc(req.method, `/channels/${m[1]}/permissions/${m[2]}`, body) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/recipients\/(\d+)$/)) && (req.method === "PUT" || req.method === "DELETE")) {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc(req.method, `/channels/${m[1]}/recipients/${m[2]}`) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/call\/(ring|stop-ringing)$/)) && req.method === "POST") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", `/channels/${m[1]}/call/${m[2]}`, await parseBody(req)) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/voice-status$/)) && req.method === "PUT") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("PUT", `/channels/${m[1]}/voice-status`, await parseBody(req)) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/send-soundboard-sound$/)) && req.method === "POST") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", `/channels/${m[1]}/send-soundboard-sound`, await parseBody(req)) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/search$/)) && req.method === "GET") {
    const qs = buildSearchQuery(searchParams);
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/channels/${m[1]}/messages/search${qs ? `?${qs}` : ""}`) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/typing$/)) && req.method === "POST") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", `/channels/${m[1]}/typing`) });
  }

  // --- Pins ---
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/pins$/)) && req.method === "GET") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/channels/${m[1]}/pins`) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/pins\/(\d+)$/)) && (req.method === "PUT" || req.method === "DELETE")) {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc(req.method, `/channels/${m[1]}/pins/${m[2]}`) });
  }

  // --- Messages (list, formatted, send, reply, forward, edit, delete, bulk-delete, ack, crosspost, thread) ---
  if ((m = pathname.match(/^\/discord\/format-messages\/(\d+)$/)) && req.method === "GET") {
    const qs = new URLSearchParams();
    qs.set("limit", String(Math.min(Number(searchParams.get("limit") || 15), 100)));
    for (const k of ["before", "after", "around"]) {
      if (searchParams.get(k)) qs.set(k, searchParams.get(k));
    }
    const r = await callDiscordRpc("GET", `/channels/${m[1]}/messages?${qs.toString()}`);
    if (!r.ok || r.status >= 400) return sendJson(res, r.status || 502, { ok: false, result: r });
    const raw = safeJsonParse(r.body, []);
    return sendJson(res, 200, { ok: true, messages: Array.isArray(raw) ? raw.map(formatMessageRecord) : [] });
  }

  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/messages$/))) {
    if (req.method === "GET") {
      const qs = new URLSearchParams();
      qs.set("limit", String(Math.min(Number(searchParams.get("limit") || 15), 100)));
      for (const k of ["before", "after", "around"]) {
        if (searchParams.get(k)) qs.set(k, searchParams.get(k));
      }
      return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/channels/${m[1]}/messages?${qs.toString()}`) });
    }
    if (req.method === "POST") {
      const body = await parseBody(req);
      const payload = { ...body };
      if (body.reply_to && isSnowflake(String(body.reply_to))) {
        payload.message_reference = { message_id: String(body.reply_to), channel_id: m[1], type: 0 };
        delete payload.reply_to;
      }
      if (body.forward_from && body.forward_from.channel_id && body.forward_from.message_id) {
        payload.message_reference = {
          type: 1,
          channel_id: String(body.forward_from.channel_id),
          message_id: String(body.forward_from.message_id),
          ...(body.forward_from.guild_id ? { guild_id: String(body.forward_from.guild_id) } : {}),
        };
        delete payload.forward_from;
      }
      if (body.silent) {
        payload.flags = (Number(payload.flags || 0) | 4096);
        delete payload.silent;
      }
      return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", `/channels/${m[1]}/messages`, payload) });
    }
  }

  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/messages\/bulk-delete$/)) && req.method === "POST") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", `/channels/${m[1]}/messages/bulk-delete`, await parseBody(req)) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/messages\/(\d+)$/))) {
    if (req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/channels/${m[1]}/messages/${m[2]}`) });
    if (req.method === "PATCH") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("PATCH", `/channels/${m[1]}/messages/${m[2]}`, await parseBody(req)) });
    if (req.method === "DELETE") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("DELETE", `/channels/${m[1]}/messages/${m[2]}`) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/messages\/(\d+)\/crosspost$/)) && req.method === "POST") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", `/channels/${m[1]}/messages/${m[2]}/crosspost`) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/messages\/(\d+)\/ack$/)) && req.method === "POST") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", `/channels/${m[1]}/messages/${m[2]}/ack`, { token: null }) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/messages\/(\d+)\/threads$/)) && req.method === "POST") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", `/channels/${m[1]}/messages/${m[2]}/threads`, await parseBody(req)) });
  }

  // --- Reactions ---
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/messages\/(\d+)\/reactions$/)) && req.method === "DELETE") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("DELETE", `/channels/${m[1]}/messages/${m[2]}/reactions`) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/messages\/(\d+)\/reactions\/([^/]+)$/))) {
    if (req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/channels/${m[1]}/messages/${m[2]}/reactions/${m[3]}`) });
    if (req.method === "PUT") {
      const type = searchParams.get("type") === "1" ? "?type=1" : "";
      return sendJson(res, 200, { ok: true, result: await callDiscordRpc("PUT", `/channels/${m[1]}/messages/${m[2]}/reactions/${m[3]}/@me${type}`) });
    }
    if (req.method === "DELETE") {
      return sendJson(res, 200, { ok: true, result: await callDiscordRpc("DELETE", `/channels/${m[1]}/messages/${m[2]}/reactions/${m[3]}/@me`) });
    }
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/messages\/(\d+)\/reactions\/([^/]+)\/(\d+)$/)) && req.method === "DELETE") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("DELETE", `/channels/${m[1]}/messages/${m[2]}/reactions/${m[3]}/${m[4]}`) });
  }

  // --- Polls ---
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/polls\/(\d+)\/answers\/(\d+)$/)) && req.method === "GET") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/channels/${m[1]}/polls/${m[2]}/answers/${m[3]}`) });
  }
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/polls\/(\d+)\/expire$/)) && req.method === "POST") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", `/channels/${m[1]}/polls/${m[2]}/expire`) });
  }

  // --- File Upload (GCS Presigned URLs — zero Discord token needed!) ---
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/upload$/)) && req.method === "POST") {
    const body = await parseBody(req);
    let fileBytes;
    let filename = String(body.filename || "").trim();
    if (typeof body.data_base64 === "string" && body.data_base64.length > 0) {
      fileBytes = Buffer.from(body.data_base64, "base64");
      if (!filename) filename = "upload.bin";
    } else if (body.file) {
      const resolved = validatePathInside(ALLOWED_UPLOAD_DIRS, body.file);
      if (!fs.existsSync(resolved)) throw new HttpError(404, "File not found");
      fileBytes = fs.readFileSync(resolved);
      if (!filename) filename = path.basename(resolved);
    } else {
      throw new HttpError(400, "Provide either file or data_base64");
    }
    if (fileBytes.length === 0 || fileBytes.length > 10 * 1024 * 1024) {
      throw new HttpError(400, "File must be between 1 byte and 10 MB");
    }
    const safeFilename = path.basename(filename).replace(/[\r\n\0/\\]/g, "_");
    const uploadedFilename = await uploadToDiscordGcs(m[1], safeFilename, fileBytes, guessMime(safeFilename));
    const msgPayload = {
      content: String(body.content || ""),
      attachments: [{
        id: "0",
        filename: safeFilename,
        uploaded_filename: uploadedFilename,
        ...(body.description ? { description: String(body.description) } : {}),
      }],
    };
    if (body.reply_to && isSnowflake(String(body.reply_to))) {
      msgPayload.message_reference = { message_id: String(body.reply_to), channel_id: m[1], type: 0 };
    }
    const result = await callDiscordRpc("POST", `/channels/${m[1]}/messages`, msgPayload);
    return sendJson(res, 200, { ok: true, uploadedFilename, bytes: fileBytes.length, result });
  }

  // --- Real Discord Voice Message (OGG/Opus + waveform + flags=8192) ---
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/voice-message$/)) && req.method === "POST") {
    const body = await parseBody(req);
    const resolved = validatePathInside(ALLOWED_UPLOAD_DIRS, body.file);
    if (!fs.existsSync(resolved)) throw new HttpError(404, "Audio file not found");
    ensureDir(AUDIO_DIR);
    let oggFile = resolved;
    let shouldUnlink = false;
    if (!resolved.toLowerCase().endsWith(".ogg")) {
      oggFile = path.join(AUDIO_DIR, `vm-${Date.now()}.ogg`);
      const conv = await execCmd("ffmpeg", [
        "-y", "-loglevel", "error", "-i", resolved,
        "-ac", "1", "-ar", "48000", "-c:a", "libopus", "-b:a", "64k", oggFile,
      ], 15000);
      if (!conv.ok || !fs.existsSync(oggFile)) throw new HttpError(500, conv.stderr || "Opus transcode failed");
      shouldUnlink = true;
    }
    try {
      const analysis = await analyzeAudioWaveform(oggFile);
      const fileBytes = fs.readFileSync(oggFile);
      const uploadedFilename = await uploadToDiscordGcs(m[1], "voice-message.ogg", fileBytes, "audio/ogg");
      const result = await callDiscordRpc("POST", `/channels/${m[1]}/messages`, {
        flags: 8192,
        attachments: [{
          id: "0",
          filename: "voice-message.ogg",
          uploaded_filename: uploadedFilename,
          duration_secs: Number(body.duration_secs || analysis.duration_secs),
          waveform: String(body.waveform || analysis.waveform),
        }],
      });
      return sendJson(res, 200, { ok: true, duration_secs: analysis.duration_secs, bytes: fileBytes.length, result });
    } finally {
      if (shouldUnlink) try { fs.unlinkSync(oggFile); } catch {}
    }
  }

  // --- Record Live & Send Voice Message ---
  if ((m = pathname.match(/^\/discord\/channels\/(\d+)\/record-voice-message$/)) && req.method === "POST") {
    const body = await parseBody(req);
    const seconds = Math.max(1, Math.min(Number(body.seconds || 3), 30));
    const target = body.target ? String(body.target).replace(/[^A-Za-z0-9_.:-]/g, "") : null;
    ensureDir(AUDIO_DIR);
    const wavFile = path.join(AUDIO_DIR, `rvm-${Date.now()}.wav`);
    const oggFile = wavFile.replace(/\.wav$/, ".ogg");
    try {
      const pwArgs = [...(target ? ["--target", target] : []), wavFile];
      await execCmd("timeout", [String(seconds + 0.5), "pw-record", ...pwArgs], (seconds + 4) * 1000);
      if (!fs.existsSync(wavFile) || fs.statSync(wavFile).size <= 44) throw new HttpError(500, "Audio capture empty");
      const conv = await execCmd("ffmpeg", [
        "-y", "-loglevel", "error", "-i", wavFile,
        "-ac", "1", "-ar", "48000", "-c:a", "libopus", "-b:a", "64k", oggFile,
      ], 15000);
      if (!conv.ok || !fs.existsSync(oggFile)) throw new HttpError(500, conv.stderr || "Opus transcode failed");
      const analysis = await analyzeAudioWaveform(oggFile);
      const fileBytes = fs.readFileSync(oggFile);
      const uploadedFilename = await uploadToDiscordGcs(m[1], "voice-message.ogg", fileBytes, "audio/ogg");
      const result = await callDiscordRpc("POST", `/channels/${m[1]}/messages`, {
        flags: 8192,
        attachments: [{
          id: "0",
          filename: "voice-message.ogg",
          uploaded_filename: uploadedFilename,
          duration_secs: analysis.duration_secs,
          waveform: analysis.waveform,
        }],
      });
      return sendJson(res, 200, { ok: true, ...analysis, bytes: fileBytes.length, result });
    } finally {
      try { fs.unlinkSync(wavFile); } catch {}
      try { fs.unlinkSync(oggFile); } catch {}
    }
  }

  // --- Stage Instances & Invites ---
  if (pathname === "/discord/stage-instances" && req.method === "POST") {
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc("POST", "/stage-instances", await parseBody(req)) });
  }
  if ((m = pathname.match(/^\/discord\/stage-instances\/(\d+)$/))) {
    if (req.method === "GET") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("GET", `/stage-instances/${m[1]}`) });
    if (req.method === "PATCH") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("PATCH", `/stage-instances/${m[1]}`, await parseBody(req)) });
    if (req.method === "DELETE") return sendJson(res, 200, { ok: true, result: await callDiscordRpc("DELETE", `/stage-instances/${m[1]}`) });
  }
  if ((m = pathname.match(/^\/discord\/invites\/([A-Za-z0-9-]+)$/)) && (req.method === "GET" || req.method === "DELETE")) {
    const qs = req.method === "GET" ? "?with_counts=true&with_expiration=true" : "";
    return sendJson(res, 200, { ok: true, result: await callDiscordRpc(req.method, `/invites/${m[1]}${qs}`) });
  }

  return false;
}
