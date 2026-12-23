import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFile } from "node:child_process";
import { promisify } from "node:util";

export const execFileAsync = promisify(execFile);

export const HOST = "127.0.0.1";
export const PORT = Number(process.env.ORCA_BRIDGE_PORT || 7842);
export const BRIDGE_VERSION = "1.0.0";
export const ORCA_BIN = process.env.ORCA_BIN || path.join(os.homedir(), ".config/orca/linux-orca-cli-shim/orca");
export const CONFIG_DIR = path.join(os.homedir(), ".config/sunbird-orca");
export const TOKEN_PATH = path.join(CONFIG_DIR, "bridge.token");
export const AUDIO_DIR = "/tmp/sunbird-orca-audio";
export const VIDEO_DIR = "/tmp/sunbird-orca-video";
export const DOWNLOAD_DIR = "/tmp/sunbird-orca-downloads";
export const MAX_BODY_BYTES = 12 * 1024 * 1024; // 12 MB (supports base64 file uploads)
export const MAX_EVENTS = 1000;
export const MAX_INBOX = 200;

export function ensureToken() {
  fs.mkdirSync(CONFIG_DIR, { recursive: true, mode: 0o700 });
  if (fs.existsSync(TOKEN_PATH)) {
    const existing = fs.readFileSync(TOKEN_PATH, "utf8").trim();
    if (existing.length >= 32) return existing;
  }
  const token = crypto.randomBytes(32).toString("hex");
  fs.writeFileSync(TOKEN_PATH, token + "\n", { mode: 0o600 });
  return token;
}

export const AUTH_TOKEN = process.env.ORCA_BRIDGE_TOKEN || ensureToken();

export function timingSafeTokenEqual(provided) {
  if (typeof provided !== "string" || provided.length === 0) return false;
  const a = Buffer.from(provided, "utf8");
  const b = Buffer.from(AUTH_TOKEN, "utf8");
  if (a.length !== b.length) return false;
  return crypto.timingSafeEqual(a, b);
}

export function isAuthorized(req) {
  const auth = req.headers.authorization || "";
  if (auth.startsWith("Bearer ")) {
    return timingSafeTokenEqual(auth.slice(7).trim());
  }
  return false;
}

export const SECURITY_HEADERS = {
  "X-Content-Type-Options": "nosniff",
  "X-Frame-Options": "DENY",
  "Cache-Control": "no-store",
  "Referrer-Policy": "no-referrer",
};

export function sendJson(res, status, data) {
  if (res.writableEnded) return;
  const payload = JSON.stringify(data);
  res.writeHead(status, {
    ...SECURITY_HEADERS,
    "Content-Type": "application/json; charset=utf-8",
    "Content-Length": Buffer.byteLength(payload),
  });
  res.end(payload);
}

export class HttpError extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

export async function parseBody(req, maxBytes = MAX_BODY_BYTES) {
  const chunks = [];
  let total = 0;
  for await (const chunk of req) {
    total += chunk.length;
    if (total > maxBytes) {
      throw new HttpError(413, `Request body exceeds ${maxBytes} bytes`);
    }
    chunks.push(chunk);
  }
  if (total === 0) return {};
  const raw = Buffer.concat(chunks).toString("utf8").trim();
  if (!raw) return {};
  try {
    return JSON.parse(raw);
  } catch {
    throw new HttpError(400, "Invalid JSON request body");
  }
}

export function execCmd(bin, args, timeout = 10000, maxBuffer = 8 * 1024 * 1024) {
  return new Promise((resolve) => {
    execFile(bin, args, { timeout, maxBuffer }, (err, stdout, stderr) => {
      resolve({
        ok: !err,
        code: err ? (err.code ?? 1) : 0,
        stdout: (stdout || "").trim(),
        stderr: (stderr || "").trim(),
        error: err ? err.message : null,
      });
    });
  });
}

export async function runOrca(args, timeoutMs = 15000, cwd = null) {
  const defaultCwd = process.env.ORCA_CWD || path.join(os.homedir(), "Descargas/phoenix-quiet");
  const effectiveCwd = cwd || (fs.existsSync(defaultCwd) ? defaultCwd : os.homedir());
  const { stdout, stderr } = await execFileAsync(ORCA_BIN, args, {
    timeout: timeoutMs,
    maxBuffer: 8 * 1024 * 1024,
    cwd: effectiveCwd,
  });
  return { stdout: (stdout || "").trim(), stderr: (stderr || "").trim() };
}

export function validatePathInside(allowedDirs, filePath) {
  if (typeof filePath !== "string" || !filePath.trim()) {
    throw new HttpError(400, "Missing file path");
  }
  const resolved = path.resolve(filePath.trim());
  const inAllowed = allowedDirs.some((dir) => {
    const base = path.resolve(dir);
    return resolved === base || resolved.startsWith(base + path.sep);
  });
  if (!inAllowed) {
    throw new HttpError(400, `File path must be inside one of: ${allowedDirs.join(", ")}`);
  }
  if (fs.existsSync(resolved)) {
    const real = fs.realpathSync(resolved);
    const realAllowed = allowedDirs.some((dir) => {
      const base = fs.existsSync(dir) ? fs.realpathSync(dir) : path.resolve(dir);
      return real === base || real.startsWith(base + path.sep);
    });
    if (!realAllowed) {
      throw new HttpError(400, "Symlink resolves outside allowed directories");
    }
    return real;
  }
  return resolved;
}

export function ensureDir(dir) {
  fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
  return dir;
}

export function isSnowflake(val) {
  return typeof val === "string" && /^\d{15,22}$/.test(val);
}

// --- Queues & Waiters ---
export const DISCORD_OUTBOX = [];
export const OUTBOX_WAITERS = [];
export const DISCORD_INBOX = [];

export const RPC_QUEUE = [];
export const RPC_WAITERS = [];
export const RPC_PENDING = new Map();

export const DISCORD_EVENTS = [];
export const EVENT_WAITERS = [];
export const SSE_CLIENTS = new Set(); // { res, filter }

// --- Live Gateway State Tracker ---
export const GATEWAY_STATE = {
  voiceStates: new Map(), // key: `${guildId || "dm"}:${userId}` -> object
  presence: new Map(), // userId -> { status, updatedAt }
  activeCalls: new Map(), // channelId -> object
  typing: new Map(), // `${channelId}:${userId}` -> timestamp
  eventCounts: Object.create(null),
  startedAt: Date.now(),
  plugin: {
    version: null,
    lastPollAt: null,
    lastEventAt: null,
    totalRpcCalls: 0,
    totalRpcErrors: 0,
    totalEventsReceived: 0,
  },
};

export function recordPluginPoll(req) {
  GATEWAY_STATE.plugin.lastPollAt = Date.now();
  const ver = req.headers["x-plugin-version"];
  if (typeof ver === "string" && ver.trim()) {
    GATEWAY_STATE.plugin.version = ver.trim().slice(0, 32);
  } else if (!GATEWAY_STATE.plugin.version) {
    GATEWAY_STATE.plugin.version = "0.4.0-or-older";
  }
}

export function ingestGatewayEvent(rawEvent) {
  const entry = {
    ...rawEvent,
    receivedAt: Date.now(),
    seq: ++GATEWAY_STATE.plugin.totalEventsReceived,
  };
  GATEWAY_STATE.plugin.lastEventAt = entry.receivedAt;
  const evName = String(entry.event || "UNKNOWN");
  GATEWAY_STATE.eventCounts[evName] = (GATEWAY_STATE.eventCounts[evName] || 0) + 1;

  // Track structured state when available
  const d = entry.data && typeof entry.data === "object" ? entry.data : null;
  if (evName === "VOICE_STATE_UPDATE") {
    const guildId = d?.guild_id || entry.guild || "dm";
    const userId = d?.user_id || entry.author || d?.member?.user?.id || null;
    if (userId) {
      const key = `${guildId}:${userId}`;
      if (!d?.channel_id && !entry.channel) {
        GATEWAY_STATE.voiceStates.delete(key);
      } else {
        GATEWAY_STATE.voiceStates.set(key, {
          guild_id: guildId === "dm" ? null : String(guildId),
          channel_id: String(d?.channel_id || entry.channel),
          user_id: String(userId),
          username: d?.member?.user?.username || null,
          nick: d?.member?.nick || null,
          session_id: d?.session_id || null,
          mute: Boolean(d?.mute),
          deaf: Boolean(d?.deaf),
          self_mute: Boolean(d?.self_mute),
          self_deaf: Boolean(d?.self_deaf),
          self_stream: Boolean(d?.self_stream),
          self_video: Boolean(d?.self_video),
          suppress: Boolean(d?.suppress),
          updatedAt: entry.receivedAt,
        });
      }
    }
  } else if (evName === "PRESENCE_UPDATE") {
    const uid = d?.user?.id || entry.author;
    if (uid) {
      GATEWAY_STATE.presence.set(String(uid), {
        status: d?.status || "unknown",
        updatedAt: entry.receivedAt,
      });
      if (GATEWAY_STATE.presence.size > 5000) {
        const firstKey = GATEWAY_STATE.presence.keys().next().value;
        GATEWAY_STATE.presence.delete(firstKey);
      }
    }
  } else if (evName === "CALL_CREATE" || evName === "CALL_UPDATE") {
    const cid = d?.channel_id || entry.channel;
    if (cid) {
      GATEWAY_STATE.activeCalls.set(String(cid), {
        channel_id: String(cid),
        region: d?.region || null,
        ringing: Array.isArray(d?.ringing) ? d.ringing : [],
        updatedAt: entry.receivedAt,
      });
    }
  } else if (evName === "CALL_DELETE") {
    const cid = d?.channel_id || entry.channel;
    if (cid) GATEWAY_STATE.activeCalls.delete(String(cid));
  } else if (evName === "TYPING_START") {
    const cid = d?.channel_id || entry.channel;
    const uid = d?.user_id || entry.author;
    if (cid && uid) {
      GATEWAY_STATE.typing.set(`${cid}:${uid}`, entry.receivedAt);
      // Prune entries older than 15s
      if (GATEWAY_STATE.typing.size > 500) {
        const cutoff = entry.receivedAt - 15000;
        for (const [k, ts] of GATEWAY_STATE.typing.entries()) {
          if (ts < cutoff) GATEWAY_STATE.typing.delete(k);
        }
      }
    }
  }

  DISCORD_EVENTS.push(entry);
  if (DISCORD_EVENTS.length > MAX_EVENTS) {
    DISCORD_EVENTS.splice(0, DISCORD_EVENTS.length - MAX_EVENTS);
  }
  notifyWaiters(EVENT_WAITERS);

  // Fan-out to SSE clients
  if (SSE_CLIENTS.size > 0) {
    const line = `id: ${entry.seq}\nevent: ${evName}\ndata: ${JSON.stringify(entry)}\n\n`;
    for (const client of SSE_CLIENTS) {
      if (client.filter && !client.filter.has(evName)) continue;
      if (client.res.writableEnded || client.res.destroyed) {
        SSE_CLIENTS.delete(client);
        continue;
      }
      try {
        client.res.write(line);
      } catch {
        SSE_CLIENTS.delete(client);
      }
    }
  }

  return entry;
}

export function notifyWaiters(list) {
  while (list.length > 0) {
    const resolve = list.shift();
    try {
      resolve();
    } catch {}
  }
}

export function waitForQueue(queue, waiters, waitMs) {
  if (queue.length > 0 || waitMs <= 0) return Promise.resolve();
  return new Promise((resolve) => {
    const done = () => {
      clearTimeout(timer);
      resolve();
    };
    const timer = setTimeout(() => {
      const idx = waiters.indexOf(done);
      if (idx !== -1) waiters.splice(idx, 1);
      resolve();
    }, waitMs);
    waiters.push(done);
  });
}

export function callDiscordRpcOnce(method, apiPath, body = null, timeoutMs = 15000) {
  const id = crypto.randomUUID();
  const safeTimeout = Math.max(500, Math.min(Number(timeoutMs || 15000), 30000));
  const rpcItem = { id, method: String(method).toUpperCase(), path: String(apiPath || ""), body };
  GATEWAY_STATE.plugin.totalRpcCalls += 1;

  const resultPromise = new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      RPC_PENDING.delete(id);
      GATEWAY_STATE.plugin.totalRpcErrors += 1;
      reject(new HttpError(504, "RPC timeout waiting for Sunbird plugin"));
    }, safeTimeout);
    RPC_PENDING.set(id, { resolve, reject, timer });
  });

  RPC_QUEUE.push(rpcItem);
  notifyWaiters(RPC_WAITERS);
  return resultPromise;
}

export async function callDiscordRpc(method, apiPath, body = null, timeoutMs = 15000) {
  const upper = String(method).toUpperCase();
  const res = await callDiscordRpcOnce(upper, apiPath, body, timeoutMs);
  // Automatic bounded retry on Discord 429 rate-limit for idempotent GET requests
  if (upper === "GET" && res && res.status === 429 && typeof res.body === "string") {
    try {
      const parsed = JSON.parse(res.body);
      const retrySec = Number(parsed?.retry_after || 0);
      if (retrySec > 0 && retrySec <= 3.5) {
        await new Promise((r) => setTimeout(r, Math.ceil(retrySec * 1000) + 100));
        return await callDiscordRpcOnce(upper, apiPath, body, timeoutMs);
      }
    } catch {}
  }
  return res;
}

export function getHealthSnapshot(statusText = null) {
  const now = Date.now();
  const lastPollAgoMs = GATEWAY_STATE.plugin.lastPollAt ? now - GATEWAY_STATE.plugin.lastPollAt : null;
  const pluginConnected = lastPollAgoMs !== null && lastPollAgoMs < 20000;
  return {
    ok: true,
    bridgeVersion: BRIDGE_VERSION,
    uptimeSec: Math.floor((now - GATEWAY_STATE.startedAt) / 1000),
    pluginConnected,
    pluginVersion: GATEWAY_STATE.plugin.version,
    lastPluginPollAgoMs: lastPollAgoMs,
    rpcQueueDepth: RPC_QUEUE.length,
    rpcPendingCount: RPC_PENDING.size,
    outboxDepth: DISCORD_OUTBOX.length,
    inboxDepth: DISCORD_INBOX.length,
    eventsBuffered: DISCORD_EVENTS.length,
    sseClients: SSE_CLIENTS.size,
    trackedVoiceStates: GATEWAY_STATE.voiceStates.size,
    trackedActiveCalls: GATEWAY_STATE.activeCalls.size,
    ...(statusText !== null ? { status: statusText } : {}),
  };
}
