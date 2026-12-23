import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";

const BASE = process.env.SUNBIRD_ORCA_BRIDGE || "http://127.0.0.1:7842";
const TOKEN = fs.readFileSync(path.join(os.homedir(), ".config/sunbird-orca/bridge.token"), "utf8").trim();
const AUTH = { Authorization: `Bearer ${TOKEN}`, "Content-Type": "application/json" };
const TEST_GUILD_ID = process.env.TEST_GUILD_ID || "";

async function req(method, ep, body = null) {
  const res = await fetch(`${BASE}${ep}`, {
    method,
    headers: AUTH,
    body: body !== null ? JSON.stringify(body) : undefined,
  });
  const data = await res.json();
  return { status: res.status, data };
}

test("Full isolated live write E2E lifecycle inside 1-member owned guild", async (t) => {
  if (!TEST_GUILD_ID) return t.skip("Set TEST_GUILD_ID to a 1-member guild you own to run live write E2E");
  // Safety guard: verify user owns the guild and member count is strictly 1
  const me = JSON.parse((await req("GET", "/discord/me")).data.result.body);
  const guild = JSON.parse((await req("GET", `/discord/guilds/${TEST_GUILD_ID}`)).data.result.body);
  assert.equal(guild.owner_id, me.id, "Refusing write test: user is not owner");
  assert.equal(guild.approximate_member_count, 1, "Refusing write test: guild has more than 1 member");

  // Create isolated temporary channel
  const chCreate = await req("POST", `/discord/guilds/${TEST_GUILD_ID}/channels`, {
    name: `orca-e2e-${Date.now().toString(36)}`,
    type: 0,
    topic: "Temporary automated E2E channel",
  });
  assert.equal(chCreate.data.result.status, 201);
  const cid = JSON.parse(chCreate.data.result.body).id;
  let tmpRoleId = null;

  try {
    // 1. Edit channel topic
    const chEdit = await req("PATCH", `/discord/channels/${cid}`, { topic: "Updated topic" });
    assert.equal(chEdit.data.result.status, 200);

    // 2. Send message
    const m1r = await req("POST", `/discord/channels/${cid}/messages`, { content: "hello e2e 🚀 café" });
    assert.equal(m1r.data.result.status, 200);
    const m1 = JSON.parse(m1r.data.result.body);

    // 3. Edit message
    const m1e = await req("PATCH", `/discord/channels/${cid}/messages/${m1.id}`, { content: "edited e2e ✅" });
    assert.equal(m1e.data.result.status, 200);
    assert.equal(JSON.parse(m1e.data.result.body).content, "edited e2e ✅");

    // 4. Reply & Silent message
    const m2r = await req("POST", `/discord/channels/${cid}/messages`, { content: "silent reply", reply_to: m1.id, silent: true });
    assert.equal(m2r.data.result.status, 200);
    const m2 = JSON.parse(m2r.data.result.body);
    assert.ok((m2.flags & 4096) !== 0, "Expected SUPPRESS_NOTIFICATIONS flag");
    assert.equal(m2.message_reference?.message_id, m1.id);

    // 5. Reaction add -> list -> remove
    const emoji = encodeURIComponent("🔥");
    assert.equal((await req("PUT", `/discord/channels/${cid}/messages/${m1.id}/reactions/${emoji}`)).data.result.status, 204);
    const voters = JSON.parse((await req("GET", `/discord/channels/${cid}/messages/${m1.id}/reactions/${emoji}`)).data.result.body);
    assert.ok(voters.some((u) => u.id === me.id));
    assert.equal((await req("DELETE", `/discord/channels/${cid}/messages/${m1.id}/reactions/${emoji}`)).data.result.status, 204);

    // 6. Pin -> list -> unpin
    assert.equal((await req("PUT", `/discord/channels/${cid}/pins/${m1.id}`)).data.result.status, 204);
    const pins = JSON.parse((await req("GET", `/discord/channels/${cid}/pins`)).data.result.body);
    assert.ok(pins.some((p) => p.id === m1.id));
    assert.equal((await req("DELETE", `/discord/channels/${cid}/pins/${m1.id}`)).data.result.status, 204);

    // 7. Typing & Ack
    assert.equal((await req("POST", `/discord/channels/${cid}/typing`)).data.result.status, 204);
    assert.equal((await req("POST", `/discord/channels/${cid}/messages/${m2.id}/ack`)).data.result.status, 200);

    // 8. Thread from message
    const thr = await req("POST", `/discord/channels/${cid}/messages/${m1.id}/threads`, { name: "e2e-thread", auto_archive_duration: 60 });
    assert.equal(thr.data.result.status, 201);
    const tid = JSON.parse(thr.data.result.body).id;
    assert.equal((await req("POST", `/discord/channels/${tid}/messages`, { content: "inside thread" })).data.result.status, 200);

    // 9. Poll create & expire
    const pollRes = await req("POST", `/discord/channels/${cid}/messages`, {
      poll: {
        question: { text: "E2E Poll?" },
        answers: [
          { answer_id: 1, poll_media: { text: "Yes" } },
          { answer_id: 2, poll_media: { text: "No" } },
        ],
        duration: 1,
        layout_type: 1,
      },
    });
    assert.equal(pollRes.data.result.status, 200);
    const pollMsg = JSON.parse(pollRes.data.result.body);
    assert.equal((await req("POST", `/discord/channels/${cid}/polls/${pollMsg.id}/expire`)).data.result.status, 200);

    // 10. Real GCS presigned PNG upload + download-attachment round-trip!
    const pngPath = "/tmp/sunbird-orca-video/e2e-upload.png";
    fs.mkdirSync("/tmp/sunbird-orca-video", { recursive: true, mode: 0o700 });
    execFileSync("ffmpeg", ["-y", "-loglevel", "error", "-f", "lavfi", "-i", "color=c=blue:s=64x64:d=0.1", "-frames:v", "1", pngPath]);
    const origSize = fs.statSync(pngPath).size;
    const up = await req("POST", `/discord/channels/${cid}/upload`, { file: pngPath, content: "uploaded via GCS", description: "Blue 64x64 test" });
    assert.equal(up.status, 200, JSON.stringify(up));
    const upMsg = JSON.parse(up.data.result.body);
    assert.equal(upMsg.attachments.length, 1);
    assert.equal(upMsg.attachments[0].filename, "e2e-upload.png");
    const dl = await req("POST", "/discord/download-attachment", { url: upMsg.attachments[0].url });
    assert.equal(dl.status, 200);
    assert.equal(dl.data.bytes, origSize);
    fs.unlinkSync(dl.data.file);
    fs.unlinkSync(pngPath);

    // 11. Real Discord Voice Message (WAV -> OGG/Opus + waveform + flags=8192)!
    const wavPath = "/tmp/sunbird-orca-audio/e2e-vm.wav";
    fs.mkdirSync("/tmp/sunbird-orca-audio", { recursive: true, mode: 0o700 });
    execFileSync("ffmpeg", ["-y", "-loglevel", "error", "-f", "lavfi", "-i", "sine=frequency=523:duration=0.8:sample_rate=48000", wavPath]);
    const vm = await req("POST", `/discord/channels/${cid}/voice-message`, { file: wavPath });
    assert.equal(vm.status, 200, JSON.stringify(vm));
    const vmMsg = JSON.parse(vm.data.result.body);
    assert.ok((vmMsg.flags & 8192) !== 0, "Expected IS_VOICE_MESSAGE flag");
    assert.ok(vmMsg.attachments[0].duration_secs > 0);
    assert.ok(vmMsg.attachments[0].waveform.length > 10);
    fs.unlinkSync(wavPath);

    // 12. Role create -> patch -> delete
    const rr = await req("POST", `/discord/guilds/${TEST_GUILD_ID}/roles`, { name: "orca-e2e-role" });
    assert.equal(rr.data.result.status, 200);
    tmpRoleId = JSON.parse(rr.data.result.body).id;
    assert.equal((await req("PATCH", `/discord/guilds/${TEST_GUILD_ID}/roles/${tmpRoleId}`, { name: "orca-e2e-role-2" })).data.result.status, 200);
    assert.equal((await req("DELETE", `/discord/guilds/${TEST_GUILD_ID}/roles/${tmpRoleId}`)).data.result.status, 204);
    tmpRoleId = null;

    // 13. Invite create -> get -> delete
    const inv = await req("POST", `/discord/channels/${cid}/invites`, { max_age: 60, max_uses: 1 });
    assert.equal(inv.data.result.status, 200);
    const code = JSON.parse(inv.data.result.body).code;
    assert.equal((await req("GET", `/discord/invites/${code}`)).data.result.status, 200);
    assert.equal((await req("DELETE", `/discord/invites/${code}`)).data.result.status, 200);

    // 14. Delete individual message
    assert.equal((await req("DELETE", `/discord/channels/${cid}/messages/${m2.id}`)).data.result.status, 204);
  } finally {
    if (tmpRoleId) {
      try { await req("DELETE", `/discord/guilds/${TEST_GUILD_ID}/roles/${tmpRoleId}`); } catch {}
    }
    // Always delete temporary channel so the test guild stays clean
    const delCh = await req("DELETE", `/discord/channels/${cid}`);
    assert.equal(delCh.data.result.status, 200);
  }
});
