import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import {
  AUDIO_DIR,
  CONFIG_DIR,
  DOWNLOAD_DIR,
  PLATFORM,
  VIDEO_DIR,
  getAllowedUserDirs,
  getConfigDir,
  getPhoenixDataDir,
  getPlatformCapabilities,
  getTempDir,
  isPathInside,
} from "../bridge/platform.mjs";

test("platform constants and directories are populated", () => {
  assert.ok(typeof PLATFORM === "string" && PLATFORM.length > 0);
  assert.ok(CONFIG_DIR.length > 0);
  assert.ok(AUDIO_DIR.length > 0);
  assert.ok(VIDEO_DIR.length > 0);
  assert.ok(DOWNLOAD_DIR.length > 0);
  assert.ok(getPhoenixDataDir().length > 0);
});

test("getConfigDir respects SUNBIRD_ORCA_CONFIG_DIR override", () => {
  const prev = process.env.SUNBIRD_ORCA_CONFIG_DIR;
  const custom = path.join(os.tmpdir(), "sunbird-orca-test-cfg");
  process.env.SUNBIRD_ORCA_CONFIG_DIR = custom;
  try {
    assert.equal(getConfigDir(), path.resolve(custom));
  } finally {
    if (prev === undefined) delete process.env.SUNBIRD_ORCA_CONFIG_DIR;
    else process.env.SUNBIRD_ORCA_CONFIG_DIR = prev;
  }
});

test("getTempDir returns a path containing subdir", () => {
  const dir = getTempDir("sunbird-orca-unit");
  assert.ok(dir.includes("sunbird-orca-unit"));
});

test("getAllowedUserDirs returns unique non-empty paths including repo root", () => {
  const dirs = getAllowedUserDirs();
  assert.ok(Array.isArray(dirs) && dirs.length >= 5);
  assert.equal(new Set(dirs).size, dirs.length);
  assert.ok(dirs.some((d) => fs.existsSync(d)));
});

test("isPathInside accepts child paths and rejects traversal", () => {
  const base = path.join(os.tmpdir(), "discord-mcp-boundary");
  assert.equal(isPathInside(base, path.join(base, "file.txt")), true);
  assert.equal(isPathInside(base, path.join(base, "nested", "file.txt")), true);
  assert.equal(isPathInside(base, path.join(base, "..", "outside.txt")), false);
});

test("getPlatformCapabilities reports platform, arch, nodeVersion, tools, features", async () => {
  const caps = await getPlatformCapabilities();
  assert.equal(caps.platform, process.platform);
  assert.equal(caps.arch, process.arch);
  assert.equal(caps.nodeVersion, process.version);
  assert.equal(typeof caps.tools, "object");
  assert.equal(typeof caps.features, "object");
  assert.equal(typeof caps.features.virtualMic, "boolean");
  assert.equal(typeof caps.features.virtualCamera, "boolean");
  assert.equal(typeof caps.features.screenshot, "boolean");
});
