import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const BASE = "http://127.0.0.1:7842";
const TOKEN = fs.readFileSync(path.join(os.homedir(), ".config/sunbird-orca/bridge.token"), "utf8").trim();
const AUTH = { Authorization: `Bearer ${TOKEN}` };

async function getJson(ep) {
  const res = await fetch(`${BASE}${ep}`, { headers: AUTH });
  assert.equal(res.status, 200, `GET ${ep} -> ${res.status}`);
  return await res.json();
}

test("GET /schema returns full route catalog", async () => {
  const d = await getJson("/schema");
  assert.equal(d.ok, true);
  assert.ok(d.namespaces.discord.length >= 10);
  assert.ok(d.namespaces.media.length >= 2);
  assert.ok(d.namespaces.orca.length >= 4);
});

test("Mentions, sticker packs, GIF search/trending, voice regions, billing/boosts work live", async () => {
  assert.ok(Array.isArray(JSON.parse((await getJson("/discord/mentions?limit=3")).result.body)));
  assert.ok(Array.isArray(JSON.parse((await getJson("/discord/sticker-packs")).result.body).sticker_packs));
  const gs = await getJson("/discord/gifs/search?q=cat&limit=20");
  assert.equal(gs.result.status, 200);
  const gt = await getJson("/discord/gifs/trending");
  assert.equal(gt.result.status, 200);
  assert.ok(Array.isArray(JSON.parse((await getJson("/discord/voice/regions")).result.body)));
  assert.ok(Array.isArray(JSON.parse((await getJson("/discord/billing/subscriptions")).result.body)));
  assert.ok(Array.isArray(JSON.parse((await getJson("/discord/premium/subscriptions")).result.body)));
});

test("GET /discord/oauth2/tokens works live and redacts any token/secret keys", async () => {
  const d = await getJson("/discord/oauth2/tokens");
  assert.equal(d.result.status, 200);
  const list = JSON.parse(d.result.body);
  assert.ok(Array.isArray(list));
  for (const item of list) {
    for (const [k, v] of Object.entries(item)) {
      if (/token|secret/i.test(k)) assert.equal(v, "<REDACTED>");
    }
  }
});

test("SQLite hex(v) decoded cache endpoints work live (even on v0.4.0!)", async () => {
  const stats = await getJson("/discord/cache/stats");
  assert.equal(stats.ok, true);
  assert.ok(stats.tables.users > 0);
  assert.ok(stats.tables.messages >= 0);

  const users = await getJson("/discord/cache/users?limit=5");
  assert.equal(users.ok, true);
  assert.ok(users.users.length > 0);
  assert.ok(users.users[0].username, `Expected decoded JSON username, got ${JSON.stringify(users.users[0])}`);

  assert.equal((await getJson("/discord/cache/drafts")).ok, true);
  assert.equal((await getJson("/discord/cache/read-states?limit=5")).ok, true);
});
