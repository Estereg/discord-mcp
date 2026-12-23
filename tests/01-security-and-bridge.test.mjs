import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const BASE = "http://127.0.0.1:7842";
const TOKEN = fs.readFileSync(path.join(os.homedir(), ".config/sunbird-orca/bridge.token"), "utf8").trim();
const AUTH = { Authorization: `Bearer ${TOKEN}` };

test("GET /health returns 200 with bridge metrics and security headers", async () => {
  const res = await fetch(`${BASE}/health`);
  assert.equal(res.status, 200);
  assert.equal(res.headers.get("x-content-type-options"), "nosniff");
  assert.equal(res.headers.get("x-frame-options"), "DENY");
  assert.equal(res.headers.get("cache-control"), "no-store");
  const d = await res.json();
  assert.equal(d.ok, true);
  assert.equal(d.bridgeVersion, "1.0.0");
  assert.ok(d.status.includes("runtimeReachable: true"));
});

test("Auth rejects missing, empty, malformed, and wrong Bearer tokens", async () => {
  for (const hdrs of [
    {},
    { Authorization: "" },
    { Authorization: "Basic abc" },
    { Authorization: "Bearer wrong-token" },
    { Authorization: `Bearer ${"0".repeat(TOKEN.length)}` },
  ]) {
    const res = await fetch(`${BASE}/agents`, { headers: hdrs });
    assert.equal(res.status, 401);
  }
});

test("Invalid JSON returns 400 and unknown route returns 404", async () => {
  const r1 = await fetch(`${BASE}/discord/rpc`, {
    method: "POST",
    headers: { ...AUTH, "Content-Type": "application/json" },
    body: "{not-json",
  });
  assert.equal(r1.status, 400);

  const r2 = await fetch(`${BASE}/does-not-exist`, { headers: AUTH });
  assert.equal(r2.status, 404);
});

test("RPC rejects invalid paths and unsupported HTTP methods", async () => {
  const r1 = await fetch(`${BASE}/discord/rpc`, {
    method: "POST",
    headers: { ...AUTH, "Content-Type": "application/json" },
    body: JSON.stringify({ method: "GET", path: "no-leading-slash" }),
  });
  assert.equal(r1.status, 400);

  const r2 = await fetch(`${BASE}/discord/rpc`, {
    method: "POST",
    headers: { ...AUTH, "Content-Type": "application/json" },
    body: JSON.stringify({ method: "TRACE", path: "/users/@me" }),
  });
  assert.equal(r2.status, 400);
});

test("POST /discord/download-attachment blocks SSRF URLs", async () => {
  for (const bad of [
    "http://cdn.discordapp.com/a.png",
    "https://127.0.0.1:7842/health",
    "https://example.com/evil.png",
    "file:///etc/passwd",
  ]) {
    const res = await fetch(`${BASE}/discord/download-attachment`, {
      method: "POST",
      headers: { ...AUTH, "Content-Type": "application/json" },
      body: JSON.stringify({ url: bad }),
    });
    assert.equal(res.status, 400, `Should block ${bad}`);
  }
});

test("Path traversal and symlink escape rejected on /audio/play and /upload", async () => {
  const r1 = await fetch(`${BASE}/audio/play`, {
    method: "POST",
    headers: { ...AUTH, "Content-Type": "application/json" },
    body: JSON.stringify({ file: "/etc/passwd" }),
  });
  assert.equal(r1.status, 400);

  const r2 = await fetch(`${BASE}/discord/channels/1223364486224679032/upload`, {
    method: "POST",
    headers: { ...AUTH, "Content-Type": "application/json" },
    body: JSON.stringify({ file: path.join(os.homedir(), ".config/sunbird-orca/bridge.token") }),
  });
  assert.equal(r2.status, 400);

  fs.mkdirSync("/tmp/sunbird-orca-audio", { recursive: true, mode: 0o700 });
  const link = "/tmp/sunbird-orca-audio/evil-link.wav";
  try { fs.unlinkSync(link); } catch {}
  fs.symlinkSync("/etc/hostname", link);
  try {
    const r3 = await fetch(`${BASE}/audio/play`, {
      method: "POST",
      headers: { ...AUTH, "Content-Type": "application/json" },
      body: JSON.stringify({ file: link }),
    });
    assert.equal(r3.status, 400);
  } finally {
    fs.unlinkSync(link);
  }
});

test("POST /orca/exec enforces strict safe allowlist", async () => {
  for (const bad of [["auth", "status"], ["cookie", "get"], ["account", "rm", "x"], ["eval", "1+1"], []]) {
    const res = await fetch(`${BASE}/orca/exec`, {
      method: "POST",
      headers: { ...AUTH, "Content-Type": "application/json" },
      body: JSON.stringify({ args: bad }),
    });
    assert.equal(res.status, 403, `Should forbid ${JSON.stringify(bad)}`);
  }
  const okRes = await fetch(`${BASE}/orca/exec`, {
    method: "POST",
    headers: { ...AUTH, "Content-Type": "application/json" },
    body: JSON.stringify({ args: ["status"] }),
  });
  assert.equal(okRes.status, 200);
});

test("Inbox lifecycle (POST -> GET -> DELETE)", async () => {
  const p = await fetch(`${BASE}/discord/inbox`, {
    method: "POST",
    headers: { ...AUTH, "Content-Type": "application/json" },
    body: JSON.stringify({ kind: "test", note: "hello-inbox" }),
  });
  assert.equal(p.status, 200);
  const g = await fetch(`${BASE}/discord/inbox`, { headers: AUTH }).then((r) => r.json());
  assert.ok(g.items.some((x) => x.note === "hello-inbox"));
  const del = await fetch(`${BASE}/discord/inbox`, { method: "DELETE", headers: AUTH }).then((r) => r.json());
  assert.equal(del.ok, true);
});

test("Gateway state tracker processes VOICE_STATE_UPDATE join/update/leave and SSE fan-out", async () => {
  const ctrl = new AbortController();
  const sseRes = await fetch(`${BASE}/discord/events/stream?event=VOICE_STATE_UPDATE`, {
    headers: AUTH,
    signal: ctrl.signal,
  });
  assert.equal(sseRes.status, 200);
  const reader = sseRes.body.getReader();
  await reader.read(); // initial retry/connected comment

  await fetch(`${BASE}/discord/events`, {
    method: "POST",
    headers: { ...AUTH, "Content-Type": "application/json" },
    body: JSON.stringify({
      event: "VOICE_STATE_UPDATE",
      guild: "999999999999999999",
      channel: "888888888888888888",
      data: { guild_id: "999999999999999999", channel_id: "888888888888888888", user_id: "777777777777777777", mute: true, self_video: true },
    }),
  });

  const chunk = await reader.read();
  const text = new TextDecoder().decode(chunk.value);
  assert.ok(text.includes("VOICE_STATE_UPDATE"));
  assert.ok(text.includes("777777777777777777"));
  ctrl.abort();

  const vs1 = await fetch(`${BASE}/discord/voice-states?guild=999999999999999999`, { headers: AUTH }).then((r) => r.json());
  assert.equal(vs1.voiceStates.length, 1);
  assert.equal(vs1.voiceStates[0].mute, true);
  assert.equal(vs1.voiceStates[0].self_video, true);

  // Leave
  await fetch(`${BASE}/discord/events`, {
    method: "POST",
    headers: { ...AUTH, "Content-Type": "application/json" },
    body: JSON.stringify({
      event: "VOICE_STATE_UPDATE",
      guild: "999999999999999999",
      data: { guild_id: "999999999999999999", channel_id: null, user_id: "777777777777777777" },
    }),
  });
  const vs2 = await fetch(`${BASE}/discord/voice-states?guild=999999999999999999`, { headers: AUTH }).then((r) => r.json());
  assert.equal(vs2.voiceStates.length, 0);
});

test("GET /discord/events supports since_seq and long-poll wakeup", async () => {
  const before = await fetch(`${BASE}/discord/events?limit=1`, { headers: AUTH }).then((r) => r.json());
  const lastSeq = before.events.at(-1)?.seq || 0;
  const pollPromise = fetch(`${BASE}/discord/events?since_seq=${lastSeq}&wait=5000&event=E2E_PING`, { headers: AUTH }).then((r) => r.json());
  setTimeout(() => {
    fetch(`${BASE}/discord/events`, {
      method: "POST",
      headers: { ...AUTH, "Content-Type": "application/json" },
      body: JSON.stringify({ event: "E2E_PING", content: "pong" }),
    });
  }, 150);
  const res = await pollPromise;
  assert.equal(res.ok, true);
  assert.ok(res.events.some((e) => e.event === "E2E_PING" && e.content === "pong"));
});

test("Validation rejects missing query params on /search and /discord/sql", async () => {
  assert.equal((await fetch(`${BASE}/search`, { headers: AUTH })).status, 400);
  assert.equal((await fetch(`${BASE}/discord/sql`, { method: "POST", headers: { ...AUTH, "Content-Type": "application/json" }, body: "{}" })).status, 400);
});

test("Oversized JSON request body rejected with 413", async () => {
  const big = "A".repeat(12 * 1024 * 1024 + 1024);
  const res = await fetch(`${BASE}/discord/inbox`, {
    method: "POST",
    headers: { ...AUTH, "Content-Type": "application/json" },
    body: JSON.stringify({ data: big }),
  });
  assert.equal(res.status, 413);
});

test("Concurrent RPC requests complete cleanly without interference", async () => {
  const results = await Promise.all([
    fetch(`${BASE}/discord/sql`, { method: "POST", headers: { ...AUTH, "Content-Type": "application/json" }, body: JSON.stringify({ query: "SELECT 1 AS a" }) }).then((r) => r.json()),
    fetch(`${BASE}/discord/sql`, { method: "POST", headers: { ...AUTH, "Content-Type": "application/json" }, body: JSON.stringify({ query: "SELECT 2 AS a" }) }).then((r) => r.json()),
    fetch(`${BASE}/discord/sql`, { method: "POST", headers: { ...AUTH, "Content-Type": "application/json" }, body: JSON.stringify({ query: "SELECT 3 AS a" }) }).then((r) => r.json()),
  ]);
  assert.deepEqual(results.map((r) => r.result.rows[0][0]), [1, 2, 3]);
});
