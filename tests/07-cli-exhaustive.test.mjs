import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync, spawn, spawnSync } from "node:child_process";

import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const CLI = path.resolve(HERE, "..", "bin", "orca-discord");
const BASE = "http://127.0.0.1:7842";
const TOKEN = fs.readFileSync(path.join(os.homedir(), ".config/sunbird-orca/bridge.token"), "utf8").trim();

test("CLI COMMANDS array has 1:1 parity with switch cases (zero drift)", () => {
  const src = fs.readFileSync(CLI, "utf8");
  const arrMatch = src.match(/const COMMANDS = \[([\s\S]*?)\];/);
  assert.ok(arrMatch, "COMMANDS array not found");
  const declared = [...arrMatch[1].matchAll(/"([a-z0-9-]+)"/g)].map((m) => m[1]);
  const cases = [...src.matchAll(/^  case "([a-z0-9-]+)":/gm)].map((m) => m[1]);
  const declaredSet = new Set(declared);
  const caseSet = new Set(cases);
  const missingCases = declared.filter((c) => c !== "help" && !caseSet.has(c));
  const missingDeclared = cases.filter((c) => !declaredSet.has(c));
  assert.deepEqual(missingCases, [], `COMMANDS without case: ${missingCases}`);
  assert.deepEqual(missingDeclared, [], `Cases missing from COMMANDS: ${missingDeclared}`);
  assert.ok(declared.length >= 120, `Expected >=120 CLI commands, got ${declared.length}`);
});

test("Every CLI command responds to --help with exit 0 and contextual usage", () => {
  const src = fs.readFileSync(CLI, "utf8");
  const arrMatch = src.match(/const COMMANDS = \[([\s\S]*?)\];/);
  const declared = [...arrMatch[1].matchAll(/"([a-z0-9-]+)"/g)].map((m) => m[1]);
  // Verify every single command via --help (fast, batched in parallel slices)
  for (const cmd of declared) {
    const r = spawnSync(CLI, [cmd, "--help"], { encoding: "utf8" });
    assert.equal(r.status, 0, `orca-discord ${cmd} --help failed: ${r.stderr}`);
    assert.ok(r.stdout.includes("orca-discord"), `Missing usage for ${cmd}`);
  }
});

test("CLI validates missing/invalid required arguments with exit 2", () => {
  for (const argv of [
    ["send"],
    ["send", "not-a-snowflake", "hi"],
    ["send", "1473657908863701043"],
    ["user"],
    ["user", "abc"],
    ["profile"],
    ["gif-search"],
    ["forum-post", "1473657908863701043", "title-only"],
  ]) {
    const r = spawnSync(CLI, argv, { encoding: "utf8" });
    assert.equal(r.status, 2, `Expected exit 2 for ${JSON.stringify(argv)}, got ${r.status}`);
    assert.ok(r.stderr.includes("Error:"), `Expected clear error for ${JSON.stringify(argv)}`);
  }
});

test("CLI executes all newly added read-only commands live", () => {
  const run = (...a) => execFileSync(CLI, a, { encoding: "utf8" });
  assert.equal(JSON.parse(run("bridge-schema")).ok, true);
  assert.ok(Array.isArray(JSON.parse(run("mentions", "2"))));
  assert.ok(Array.isArray(JSON.parse(run("voice-regions"))));
  assert.ok(JSON.parse(run("sticker-packs")).sticker_packs);
  assert.ok(Array.isArray(JSON.parse(run("subscriptions"))));
  assert.ok(Array.isArray(JSON.parse(run("boosts"))));
  assert.ok(Array.isArray(JSON.parse(run("oauth2-apps"))));
  assert.ok(JSON.parse(run("gif-search", "cat", "--limit", "20")).length >= 1);
  assert.equal(JSON.parse(run("cache-stats")).ok, true);
  assert.equal(JSON.parse(run("cache-users", "Wumpus")).ok, true);
  assert.equal(JSON.parse(run("cache-drafts")).ok, true);
  assert.equal(JSON.parse(run("cache-read-states")).ok, true);
  assert.ok(JSON.parse(run("threads", "1473657908863701043")).threads);
  assert.equal(JSON.parse(run("orca-exec", "status")).ok, true);
});

test("CLI events --follow streams live SSE event and exits cleanly on SIGINT", async () => {
  const proc = spawn(CLI, ["events", "--follow", "--event", "CLI_SSE_TEST"], { stdio: ["ignore", "pipe", "pipe"] });
  let out = "";
  proc.stdout.on("data", (d) => { out += d.toString("utf8"); });
  await new Promise((r) => setTimeout(r, 300));
  await fetch(`${BASE}/discord/events`, {
    method: "POST",
    headers: { Authorization: `Bearer ${TOKEN}`, "Content-Type": "application/json" },
    body: JSON.stringify({ event: "CLI_SSE_TEST", content: "sse-ok" }),
  });
  await new Promise((r) => setTimeout(r, 400));
  proc.kill("SIGINT");
  const code = await new Promise((r) => proc.on("close", (c) => r(c)));
  assert.ok(out.includes("CLI_SSE_TEST") && out.includes("sse-ok"), `Expected SSE output, got: ${out}`);
  assert.equal(code, 0);
});
