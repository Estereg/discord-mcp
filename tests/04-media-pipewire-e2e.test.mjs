import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";

const BASE = "http://127.0.0.1:7842";
const TOKEN = fs.readFileSync(path.join(os.homedir(), ".config/sunbird-orca/bridge.token"), "utf8").trim();
const AUTH = { Authorization: `Bearer ${TOKEN}`, "Content-Type": "application/json" };

async function req(method, ep, body = null) {
  const res = await fetch(`${BASE}${ep}`, {
    method,
    headers: AUTH,
    body: body !== null ? JSON.stringify(body) : undefined,
  });
  return { status: res.status, data: await res.json() };
}

test("Audio devices, streams, and redacted Phoenix preferences", async () => {
  const dev = (await req("GET", "/audio/devices")).data;
  assert.equal(dev.ok, true);
  assert.ok(Array.isArray(dev.sinks) && dev.sinks.length > 0);
  assert.ok(Array.isArray(dev.sources) && dev.sources.length > 0);

  const st = (await req("GET", "/audio/streams")).data;
  assert.equal(st.ok, true);

  const prefs = (await req("GET", "/audio/phoenix-prefs")).data;
  assert.equal(prefs.ok, true);
  assert.ok(prefs.prefs["desktop.voice"]);
  for (const k of Object.keys(prefs.prefs)) {
    assert.ok(!/token|secret|pass|salt|restore/i.test(k), `Sensitive key leaked: ${k}`);
  }
});

test("Real bidirectional PipeWire virtual mic audio loopback (440 Hz tone -> record -> volumedetect)", async () => {
  const c = await req("POST", "/audio/virtual-mic/create", {});
  assert.equal(c.data.ok, true);
  try {
    const recPromise = req("POST", "/audio/record", { seconds: 2, format: "ogg", target: "orca_virtual_mic" });
    await new Promise((r) => setTimeout(r, 300));
    const tone = await req("POST", "/audio/virtual-mic/tone", { frequency: 440, duration: 1.0, target: "orca_mic_sink" });
    assert.equal(tone.data.ok, true);
    const rec = await recPromise;
    assert.equal(rec.status, 200);
    assert.equal(rec.data.ok, true);
    assert.equal(rec.data.format, "ogg");
    assert.ok(rec.data.bytes > 1000);
    assert.ok(rec.data.waveform.length > 10);
    assert.ok(rec.data.mean_volume_db !== null && rec.data.mean_volume_db > -40, `Expected non-silent tone, got ${rec.data.mean_volume_db} dB`);
    fs.unlinkSync(rec.data.file);
  } finally {
    await req("DELETE", "/audio/virtual-mic");
  }
});

test("PipeWire virtual camera (pattern -> text -> image -> video) flips portal Camera true and delivers real PNG frames", async () => {
  let capturedPng = null;
  const tmpMp4 = "/tmp/sunbird-orca-video/e2e-cam.mp4";
  try {
    // 1. Pattern mode
    const s1 = await req("POST", "/video/virtual-camera/start", { mode: "pattern", width: 320, height: 240, fps: 30, pattern: "smpte" });
    assert.equal(s1.status, 200);
    assert.equal(s1.data.ok, true);
    await new Promise((r) => setTimeout(r, 400));

    // Verify org.freedesktop.portal.Camera.IsCameraPresent === true!
    const portal = (await req("GET", "/video/portal-camera")).data;
    assert.equal(portal.isCameraPresent, true, `Expected portal camera present, got ${portal.raw}`);

    // Verify video devices lists orca_virtual_cam with mediaRole=Camera
    const vdev = (await req("GET", "/video/devices")).data;
    assert.ok(vdev.pipewireVideoSources.some((n) => n.name === "orca_virtual_cam" && n.mediaRole === "Camera"));

    // Verify real frame delivery via pipewiresrc -> PNG!
    const f1 = (await req("POST", "/video/capture-frame", { width: 320, height: 240 })).data;
    assert.equal(f1.ok, true, JSON.stringify(f1));
    assert.equal(f1.rawBytes, 320 * 240 * 1.5);
    const hdr = fs.readFileSync(f1.file).subarray(0, 4);
    assert.deepEqual(hdr, Buffer.from([0x89, 0x50, 0x4e, 0x47]), "Captured file must be a valid PNG");
    capturedPng = f1.file;

    // 2. Text mode (FFmpeg -> GStreamer pipewiresink)
    const s2 = await req("POST", "/video/virtual-camera/start", { mode: "text", width: 320, height: 240, fps: 15, text: "Orca E2E" });
    assert.equal(s2.data.ok, true);
    await new Promise((r) => setTimeout(r, 600));
    const f2 = (await req("POST", "/video/capture-frame", { width: 320, height: 240 })).data;
    assert.equal(f2.ok, true, JSON.stringify(f2));
    fs.unlinkSync(f2.file);

    // 3. Image mode (using the captured PNG)
    const s3 = await req("POST", "/video/virtual-camera/start", { mode: "image", width: 320, height: 240, fps: 15, file: capturedPng });
    assert.equal(s3.data.ok, true);
    await new Promise((r) => setTimeout(r, 600));
    const f3 = (await req("POST", "/video/capture-frame", { width: 320, height: 240 })).data;
    assert.equal(f3.ok, true, JSON.stringify(f3));
    fs.unlinkSync(f3.file);

    // 4. Video mode (with generated MP4)
    fs.mkdirSync("/tmp/sunbird-orca-video", { recursive: true, mode: 0o700 });
    execFileSync("ffmpeg", ["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=15:duration=1", "-c:v", "libx264", "-pix_fmt", "yuv420p", tmpMp4]);
    const s4 = await req("POST", "/video/virtual-camera/start", { mode: "video", width: 320, height: 240, fps: 15, file: tmpMp4 });
    assert.equal(s4.data.ok, true);
    const st = (await req("GET", "/video/virtual-camera")).data;
    assert.equal(st.running, true);
    assert.equal(st.meta.mode, "video");
  } finally {
    await req("DELETE", "/video/virtual-camera");
    if (capturedPng && fs.existsSync(capturedPng)) fs.unlinkSync(capturedPng);
    if (fs.existsSync(tmpMp4)) fs.unlinkSync(tmpMp4);
  }
  await new Promise((r) => setTimeout(r, 400));
  const portalAfter = (await req("GET", "/video/portal-camera")).data;
  assert.equal(portalAfter.isCameraPresent, false);
});

test("Wayland screenshot capture (fullscreen) and ScreenCast status", async () => {
  const shot = (await req("POST", "/video/screenshot", { mode: "fullscreen" })).data;
  assert.equal(shot.ok, true);
  assert.ok(shot.bytes > 1000);
  fs.unlinkSync(shot.file);

  const sc = (await req("GET", "/video/screencast")).data;
  assert.equal(sc.ok, true);
  assert.equal(sc.scriptAvailable, true);
});

test("Continuous Wayland screen mode streams live frames into Orca_Virtual_Camera", async () => {
  try {
    const start = (await req("POST", "/video/virtual-camera/start", { mode: "screen", width: 320, height: 180, fps: 4 })).data;
    assert.equal(start.ok, true, JSON.stringify(start));
    await new Promise((r) => setTimeout(r, 900));
    const frame = (await req("POST", "/video/capture-frame", { width: 320, height: 180 })).data;
    assert.equal(frame.ok, true, JSON.stringify(frame));
    assert.equal(frame.rawBytes, 320 * 180 * 1.5);
    fs.unlinkSync(frame.file);
  } finally {
    await req("DELETE", "/video/virtual-camera");
  }
});

test("Simultaneous audio + video streaming (withAudio=true) and dynamic resolution switch (320x240 -> 640x360)", async () => {
  const avMp4 = "/tmp/sunbird-orca-video/e2e-av.mp4";
  fs.mkdirSync("/tmp/sunbird-orca-video", { recursive: true, mode: 0o700 });
  execFileSync("ffmpeg", [
    "-y", "-loglevel", "error",
    "-f", "lavfi", "-i", "testsrc=size=320x240:rate=15:duration=2",
    "-f", "lavfi", "-i", "sine=frequency=660:sample_rate=48000:duration=2",
    "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", avMp4,
  ]);
  await req("POST", "/audio/virtual-mic/create", {});
  try {
    const start = (await req("POST", "/video/virtual-camera/start", {
      mode: "video", width: 320, height: 240, fps: 15, file: avMp4, withAudio: true,
    })).data;
    assert.equal(start.ok, true, JSON.stringify(start));
    await new Promise((r) => setTimeout(r, 700));
    const [frame, audio] = await Promise.all([
      req("POST", "/video/capture-frame", { width: 320, height: 240 }),
      req("POST", "/audio/record", { seconds: 1, format: "wav", target: "orca_virtual_mic" }),
    ]);
    assert.equal(frame.data.ok, true, JSON.stringify(frame.data));
    assert.equal(frame.data.rawBytes, 320 * 240 * 1.5);
    assert.equal(audio.data.ok, true, JSON.stringify(audio.data));
    assert.ok(audio.data.mean_volume_db !== null && audio.data.mean_volume_db > -45, `Expected non-silent A/V audio, got ${audio.data.mean_volume_db} dB`);
    fs.unlinkSync(frame.data.file);
    fs.unlinkSync(audio.data.file);

    // Dynamic resolution switch to 640x360
    const sw = (await req("POST", "/video/virtual-camera/start", { mode: "pattern", width: 640, height: 360, fps: 30, pattern: "ball" })).data;
    assert.equal(sw.ok, true);
    await new Promise((r) => setTimeout(r, 500));
    const frameHd = (await req("POST", "/video/capture-frame", { width: 640, height: 360 })).data;
    assert.equal(frameHd.ok, true, JSON.stringify(frameHd));
    assert.equal(frameHd.rawBytes, 640 * 360 * 1.5);
    fs.unlinkSync(frameHd.file);
  } finally {
    await req("DELETE", "/video/virtual-camera");
    await req("DELETE", "/audio/virtual-mic");
    if (fs.existsSync(avMp4)) fs.unlinkSync(avMp4);
  }
});
