import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync, spawn } from "node:child_process";

import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const BASE = process.env.SUNBIRD_ORCA_BRIDGE || "http://127.0.0.1:7842";
const TOKEN = fs.readFileSync(path.join(os.homedir(), ".config/sunbird-orca/bridge.token"), "utf8").trim();
const AUTH = { Authorization: `Bearer ${TOKEN}` };
const CLI = path.resolve(HERE, "..", "bin", "orca-discord");
const MCP = path.resolve(HERE, "..", "mcp", "server.mjs");

test("Orca bridge endpoints expose schema (440 commands) and core namespaces", async () => {
  const schema = await fetch(`${BASE}/orca/schema`, { headers: AUTH }).then((r) => r.json());
  assert.equal(schema.ok, true);
  assert.ok(schema.commandCount >= 400, `Expected >=400 commands, got ${schema.commandCount}`);

  for (const ep of [
    "/agents", "/sessions", "/worktrees", "/hosts", "/environments",
    "/orca/repos", "/orca/projects", "/orca/terminals",
    "/orca/orchestration/runs", "/orca/orchestration/tasks",
    "/orca/automations", "/orca/bots", "/orca/skills",
    "/orca/mcp", "/orca/plugins", "/orca/accounts", "/orca/ports",
  ]) {
    const res = await fetch(`${BASE}${ep}`, { headers: AUTH });
    assert.equal(res.status, 200, `GET ${ep} returned ${res.status}`);
    const d = await res.json();
    assert.equal(d.ok, true, `GET ${ep} ok=false`);
  }
});

test("orca-discord CLI commands work end-to-end", async () => {
  const run = (...args) => execFileSync(CLI, args, { encoding: "utf8" });
  assert.ok(run("help").includes("orca-discord v1.0.0"));
  assert.ok(run("completion", "bash").includes("complete -F _orca_discord"));
  assert.ok(run("completion", "zsh").includes("#compdef orca-discord"));
  assert.equal(JSON.parse(run("health")).ok, true);
  assert.equal(JSON.parse(run("capabilities")).ok, true);
  assert.ok(JSON.parse(run("me")).username);
  assert.ok(Array.isArray(JSON.parse(run("guilds"))));
  assert.ok(Array.isArray(JSON.parse(run("dms"))));
  assert.equal(typeof JSON.parse(run("online-friends")).online_friends, "number");
  assert.ok(Array.isArray(JSON.parse(run("tables")).rows));
  assert.ok(Array.isArray(JSON.parse(run("events", "5"))));
  assert.ok(Array.isArray(JSON.parse(run("audio-devices")).sinks));
  assert.equal(JSON.parse(run("video-devices")).ok, true);
  assert.equal(JSON.parse(run("orca-agents")).ok, true);
  assert.ok(JSON.parse(run("orca-schema")).commandCount >= 400);

  let failed = false;
  try { run("nonexistent-command"); } catch { failed = true; }
  assert.equal(failed, true);
});

test("MCP JSON-RPC 2.0 stdio server initializes, lists 48 tools, and executes live tools", async () => {
  const proc = spawn("node", [MCP], { stdio: ["pipe", "pipe", "pipe"] });
  const lines = [];
  let buf = "";
  proc.stdout.on("data", (d) => {
    buf += d.toString("utf8");
    let idx;
    while ((idx = buf.indexOf("\n")) !== -1) {
      lines.push(JSON.parse(buf.slice(0, idx)));
      buf = buf.slice(idx + 1);
    }
  });
  const waitForId = (id) => new Promise((resolve, reject) => {
    const start = Date.now();
    const t = setInterval(() => {
      const found = lines.find((l) => l.id === id);
      if (found) { clearInterval(t); resolve(found); }
      else if (Date.now() - start > 10000) { clearInterval(t); reject(new Error(`Timeout waiting for MCP id ${id}`)); }
    }, 30);
  });
  try {
    proc.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: {} }) + "\n");
    const r1 = await waitForId(1);
    assert.equal(r1.result.serverInfo.name, "sunbird-orca-discord");

    proc.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 2, method: "tools/list" }) + "\n");
    const r2 = await waitForId(2);
    assert.equal(r2.result.tools.length, 48);

    proc.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 3, method: "tools/call", params: { name: "discord_online_friends", arguments: {} } }) + "\n");
    const r3 = await waitForId(3);
    assert.ok(!r3.result.isError);
    assert.equal(typeof JSON.parse(r3.result.content[0].text).online_friends, "number");

    proc.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 4, method: "tools/call", params: { name: "media_video_devices", arguments: {} } }) + "\n");
    const r4 = await waitForId(4);
    assert.ok(!r4.result.isError);
    assert.equal(JSON.parse(r4.result.content[0].text).ok, true);

    proc.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 5, method: "unknown/method" }) + "\n");
    const r5 = await waitForId(5);
    assert.equal(r5.error.code, -32601);
  } finally {
    proc.kill("SIGTERM");
  }
});
