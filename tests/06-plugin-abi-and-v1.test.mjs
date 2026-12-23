import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WASM = path.join(os.homedir(), ".local/share/discord-phoenix/sunbird/plugins/orca-control.wasm");
const HOST = path.join(os.homedir(), ".local/share/sunbird/libphoenix.so");
const SRC = path.resolve(HERE, "..", "plugin", "orca-control", "src", "lib.rs");
const BASE = "http://127.0.0.1:7842";
const TOKEN = fs.readFileSync(path.join(os.homedir(), ".config/sunbird-orca/bridge.token"), "utf8").trim();

test("Installed orca-control.wasm is a valid WASM Component with 0600 permissions", () => {
  const st = fs.statSync(WASM);
  assert.equal(st.mode & 0o777, 0o600);
  const hdr = fs.readFileSync(WASM).subarray(0, 8);
  assert.deepEqual(hdr, Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x0d, 0x00, 0x01, 0x00]));
});

test("orca-control.wasm ABI strictly matches installed libphoenix.so (no missing interfaces or v0.8.5-only imports)", () => {
  const wasm = fs.readFileSync(WASM).toString("latin1");
  const host = fs.readFileSync(HOST).toString("latin1");
  const ifaces = [...new Set(wasm.match(/sunbird:plugin\/[a-z0-9-]+@[0-9.]+/g) || [])];
  assert.ok(ifaces.length >= 18);
  for (const i of ifaces) {
    assert.ok(host.includes(i), `Missing WIT interface in host libphoenix.so: ${i}`);
  }
  for (const forbidden of ["open-floating-panel", "add-message-click", "keys-held"]) {
    assert.ok(!wasm.includes(forbidden), `Unused v0.8.5 symbol found: ${forbidden}`);
  }
});

test("orca-control/src/lib.rs contains no TODO/FIXME/unimplemented!/todo!/unsafe", () => {
  const src = fs.readFileSync(SRC, "utf8");
  for (const pat of [/TODO/, /FIXME/, /unimplemented!\(/, /todo!\(/, /\bunsafe\s*\{/]) {
    assert.ok(!pat.test(src), `Found disallowed pattern ${pat} in lib.rs`);
  }
});

test("orca-control v1.1.0 live host/UI/appearance/voice RPCs work in running Discord Phoenix", async () => {
  const cap = await fetch(`${BASE}/discord/capabilities`, { headers: { Authorization: `Bearer ${TOKEN}` } }).then((r) => r.json());
  assert.match(cap.pluginVersion || "", /^1\./, `Expected plugin v1.x loaded, got ${cap.pluginVersion}`);
  assert.equal(cap.capabilities.nativeClientVoiceToggle, true);
  assert.equal(cap.capabilities.nativeAccountSwitch, true);
  for (const ep of ["/discord/host-info", "/discord/current-place", "/discord/appearance/fonts"]) {
    const res = await fetch(`${BASE}${ep}`, { headers: { Authorization: `Bearer ${TOKEN}` } });
    assert.equal(res.status, 200);
    const d = await res.json();
    assert.equal(d.ok, true);
    assert.equal(d.result.ok, true, `Failed ${ep}: ${JSON.stringify(d.result)}`);
  }
  const th = await fetch(`${BASE}/discord/appearance/themes`, { headers: { Authorization: `Bearer ${TOKEN}` } }).then((r) => r.json());
  assert.equal(th.ok, true);
  assert.ok(th.result.ok === true || /NotOnThisPlatform/.test(th.result.error || ""));

  const toastRes = await fetch(`${BASE}/discord/ui/toast`, {
    method: "POST",
    headers: { Authorization: `Bearer ${TOKEN}`, "Content-Type": "application/json" },
    body: JSON.stringify({ text: "Sunbird v0.8.5 + orca-control v1.1.0 E2E OK" }),
  }).then((r) => r.json());
  assert.equal(toastRes.ok, true);
  assert.equal(toastRes.result.ok, true);
});
