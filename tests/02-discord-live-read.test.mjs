import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const BASE = process.env.SUNBIRD_ORCA_BRIDGE || "http://127.0.0.1:7842";
const TOKEN = fs.readFileSync(path.join(os.homedir(), ".config/sunbird-orca/bridge.token"), "utf8").trim();
const AUTH = { Authorization: `Bearer ${TOKEN}` };

async function getJson(ep) {
  const res = await fetch(`${BASE}${ep}`, { headers: AUTH });
  assert.equal(res.status, 200, `GET ${ep} returned ${res.status}`);
  const d = await res.json();
  assert.equal(d.ok, true, `GET ${ep} ok=false`);
  return d;
}

test("Capabilities and live state report plugin status", async () => {
  const cap = await getJson("/discord/capabilities");
  assert.equal(cap.capabilities.rest, true);
  assert.equal(cap.capabilities.gcsFileUpload, true);
  assert.equal(cap.capabilities.voiceMessages, true);
  const st = await getJson("/discord/state");
  assert.ok(Array.isArray(st.voiceStates));
  assert.equal(typeof st.eventCounts, "object");
});

test("User & social endpoints work live (/me, /user, /profile, /relationships, /online-friends, /gifs, /connections)", async () => {
  const me = JSON.parse((await getJson("/discord/me")).result.body);
  assert.ok(me.id && me.username);
  const userResp = (await getJson(`/discord/users/${me.id}`)).result;
  assert.ok([200, 429].includes(userResp.status), `Unexpected /users/:id status ${userResp.status}`);
  if (userResp.status === 200) {
    assert.equal(JSON.parse(userResp.body).id, me.id);
  }
  const profile = JSON.parse((await getJson(`/discord/users/${me.id}/profile`)).result.body);
  assert.equal(profile.user.id, me.id);
  const rels = JSON.parse((await getJson("/discord/relationships")).result.body);
  assert.ok(Array.isArray(rels));
  const of = (await getJson("/discord/online-friends")).result;
  assert.equal(of.ok, true);
  assert.equal(typeof of.online_friends, "number");
  const gifs = (await getJson("/discord/favorite-gifs")).result;
  assert.equal(gifs.ok, true);
  assert.ok(Array.isArray(gifs.gifs));
  const conns = JSON.parse((await getJson("/discord/connections")).result.body);
  assert.ok(Array.isArray(conns));
});

test("Guild & DMs & Soundboard endpoints work live", async () => {
  const guilds = JSON.parse((await getJson("/discord/guilds")).result.body);
  assert.ok(Array.isArray(guilds) && guilds.length > 0);
  const dms = JSON.parse((await getJson("/discord/dms")).result.body);
  assert.ok(Array.isArray(dms));
  const sb = JSON.parse((await getJson("/discord/soundboard-default-sounds")).result.body);
  assert.ok(Array.isArray(sb) && sb.length > 0);
});

test("Owned test guild full metadata endpoints work live", async (t) => {
  const gid = process.env.TEST_GUILD_ID;
  const cid = process.env.TEST_CHANNEL_ID;
  if (!gid) return t.skip("Set TEST_GUILD_ID to run guild metadata live test");
  for (const sub of ["", "/channels", "/roles", "/emojis", "/stickers", "/invites", "/audit-log", "/audit-logs", "/scheduled-events", "/webhooks", "/regions"]) {
    const d = await getJson(`/discord/guilds/${gid}${sub}`);
    assert.equal(d.result.ok, true, `Failed ${gid}${sub}`);
    assert.equal(d.result.status, 200, `Status ${d.result.status} on ${gid}${sub}`);
  }
  if (cid) {
    const ts = await getJson(`/discord/channels/${cid}/threads/search?archived=false`);
    assert.equal(ts.result.status, 200);
    assert.ok(Array.isArray(JSON.parse(ts.result.body).threads));
  }
});

test("Guild search and real client members-search work live", async (t) => {
  const sgid = process.env.TEST_SEARCH_GUILD_ID;
  const said = process.env.TEST_SEARCH_AUTHOR_ID;
  const mquery = process.env.TEST_MEMBER_QUERY;
  if (!sgid || !said || !mquery) {
    return t.skip("Set TEST_SEARCH_GUILD_ID, TEST_SEARCH_AUTHOR_ID, and TEST_MEMBER_QUERY");
  }
  const sr = await getJson(`/discord/guilds/${sgid}/search?author_id=${said}`);
  assert.equal(sr.result.status, 200);
  const body = JSON.parse(sr.result.body);
  assert.ok(Array.isArray(body.messages));

  const ms = await fetch(`${BASE}/discord/guilds/${sgid}/members-search`, {
    method: "POST",
    headers: { ...AUTH, "Content-Type": "application/json" },
    body: JSON.stringify({ and_query: { usernames: { or_query: [mquery] } }, limit: 3 }),
  }).then((r) => r.json());
  assert.equal(ms.result.status, 200);
  const parsed = JSON.parse(ms.result.body);
  assert.ok(Array.isArray(parsed.members) && parsed.members.length >= 1);
});

test("Formatted messages include rich fields", async (t) => {
  const cid = process.env.TEST_DM_CHANNEL_ID || process.env.TEST_CHANNEL_ID;
  if (!cid) return t.skip("Set TEST_DM_CHANNEL_ID or TEST_CHANNEL_ID");
  const d = await getJson(`/discord/format-messages/${cid}?limit=20`);
  assert.ok(Array.isArray(d.messages));
});

test("SQLite cache tables and parameterized SQL work live", async () => {
  const t = await getJson("/discord/sql/tables");
  assert.equal(t.result.ok, true);
  assert.ok(t.result.rows.length >= 10);
  const q = await fetch(`${BASE}/discord/sql`, {
    method: "POST",
    headers: { ...AUTH, "Content-Type": "application/json" },
    body: JSON.stringify({ query: "SELECT name FROM sqlite_master WHERE type=? AND name=?", args: ["table", "messages"] }),
  }).then((r) => r.json());
  assert.equal(q.result.ok, true);
  assert.equal(q.result.rows.length, 1);
});

test("Channel pins endpoint works live", async (t) => {
  const cid = process.env.TEST_CHANNEL_ID;
  if (!cid) return t.skip("Set TEST_CHANNEL_ID to run pins live test");
  const d = await getJson(`/discord/channels/${cid}/pins`);
  assert.equal(d.result.status, 200);
});
