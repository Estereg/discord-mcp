import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawn } from "node:child_process";
import {
  AUDIO_DIR,
  VIDEO_DIR,
  DOWNLOAD_DIR,
  HttpError,
  ensureDir,
  execCmd,
  parseBody,
  sendJson,
  validatePathInside,
} from "../state.mjs";

import {
  CONFIG_DIR,
  IS_WINDOWS,
  SCREENCAST_SCRIPT,
  getAllowedUserDirs,
  getPhoenixDataDir,
  getPythonBin,
} from "../platform.mjs";

const ALLOWED_MEDIA_READ_DIRS = [
  AUDIO_DIR,
  VIDEO_DIR,
  DOWNLOAD_DIR,
  ...getAllowedUserDirs(),
];

let VIRTUAL_MIC_MODULES = [];
let VIRTUAL_CAM_PROCS = [];
let VIRTUAL_CAM_META = null;
let VIRTUAL_CAM_TIMER = null;
let SCREENCAST_PROC = null;
let SCREENCAST_META = null;

function stopVirtualCamSync() {
  if (VIRTUAL_CAM_TIMER) {
    clearTimeout(VIRTUAL_CAM_TIMER);
    VIRTUAL_CAM_TIMER = null;
  }
  // Kill upstream producers before downstream consumers to avoid EPIPE
  for (const p of VIRTUAL_CAM_PROCS) {
    try {
      if (p?.stdout) p.stdout.unpipe?.();
      if (p && !p.killed) p.kill("SIGTERM");
    } catch {}
  }
  for (const p of VIRTUAL_CAM_PROCS) {
    try {
      if (p?.stdin && !p.stdin.destroyed) p.stdin.destroy();
      if (p?.stdout && !p.stdout.destroyed) p.stdout.destroy();
    } catch {}
  }
  VIRTUAL_CAM_PROCS = [];
  VIRTUAL_CAM_META = null;
  try { fs.unlinkSync(path.join(VIDEO_DIR, "live-screen.png")); } catch {}
}

function stopScreencastSync() {
  if (SCREENCAST_PROC && !SCREENCAST_PROC.killed) {
    try {
      SCREENCAST_PROC.kill("SIGTERM");
    } catch {}
  }
  SCREENCAST_PROC = null;
  SCREENCAST_META = null;
}

export async function cleanupMedia() {
  stopVirtualCamSync();
  stopScreencastSync();
  for (const mod of VIRTUAL_MIC_MODULES) {
    await execCmd("pactl", ["unload-module", mod], 3000);
  }
  VIRTUAL_MIC_MODULES = [];
}

function parsePactlBlocks(text) {
  const blocks = [];
  let cur = null;
  for (const line of text.split("\n")) {
    const hdr = line.match(/^(Sink Input|Source Output|Sink|Source)\s+#(\d+)/);
    if (hdr) {
      if (cur) blocks.push(cur);
      cur = { kind: hdr[1], id: Number(hdr[2]), props: {} };
      continue;
    }
    if (!cur) continue;
    const kv = line.match(/^\s+([A-Za-z0-9_.-]+):\s*(.*)$/);
    if (kv) {
      cur[kv[1].toLowerCase().replace(/\s+/g, "_")] = kv[2].trim();
      continue;
    }
    const prop = line.match(/^\s+([A-Za-z0-9_.-]+)\s*=\s*"(.*)"\s*$/);
    if (prop) {
      cur.props[prop[1]] = prop[2];
    }
  }
  if (cur) blocks.push(cur);
  return blocks;
}

export async function analyzeAudioWaveform(filePath) {
  const probe = await execCmd("ffprobe", [
    "-v", "error",
    "-show_entries", "format=duration",
    "-of", "default=noprint_wrappers=1:nokey=1",
    filePath,
  ], 5000);
  const durationSecs = Math.max(0.1, Number.parseFloat(probe.stdout) || 0.5);

  const vol = await execCmd("ffmpeg", [
    "-i", filePath,
    "-af", "volumedetect",
    "-f", "null", "-",
  ], 8000);
  const meanMatch = vol.stderr.match(/mean_volume:\s*([-\d.]+)\s*dB/);
  const maxMatch = vol.stderr.match(/max_volume:\s*([-\d.]+)\s*dB/);

  // Extract raw signed 16-bit mono PCM at 1000 Hz to build a 256-sample Discord waveform
  const pcmFile = path.join(ensureDir(AUDIO_DIR), `wf-${Date.now()}-${Math.random().toString(36).slice(2, 6)}.pcm`);
  let waveform = Buffer.alloc(64, 32).toString("base64");
  try {
    const conv = await execCmd("ffmpeg", [
      "-y", "-loglevel", "error",
      "-i", filePath,
      "-ac", "1", "-ar", "1000", "-f", "s16le", pcmFile,
    ], 8000);
    if (conv.ok && fs.existsSync(pcmFile)) {
      const buf = fs.readFileSync(pcmFile);
      const totalSamples = Math.floor(buf.length / 2);
      const buckets = Math.min(256, Math.max(32, Math.ceil(durationSecs * 10)));
      const out = Buffer.alloc(buckets);
      const step = Math.max(1, Math.floor(totalSamples / buckets));
      for (let i = 0; i < buckets; i++) {
        let peak = 0;
        const start = i * step;
        const end = Math.min(totalSamples, start + step);
        for (let j = start; j < end; j++) {
          const v = Math.abs(buf.readInt16LE(j * 2));
          if (v > peak) peak = v;
        }
        out[i] = Math.min(255, Math.round((peak / 32768) * 255));
      }
      waveform = out.toString("base64");
    }
  } finally {
    try { fs.unlinkSync(pcmFile); } catch {}
  }

  return {
    duration_secs: Number(durationSecs.toFixed(2)),
    mean_volume_db: meanMatch ? Number.parseFloat(meanMatch[1]) : null,
    max_volume_db: maxMatch ? Number.parseFloat(maxMatch[1]) : null,
    waveform,
  };
}

function getCameraGstProps(nodeName = "orca_virtual_cam", description = "Orca_Virtual_Camera") {
  const safeName = nodeName.replace(/[^A-Za-z0-9_-]/g, "_");
  const safeDesc = description.replace(/[^A-Za-z0-9_-]/g, "_");
  return `p,media.class=Video/Source,media.role=Camera,node.name=${safeName},node.description=${safeDesc}`;
}

function spawnPipewireSinkFromFd(width, height, fps, nodeName = "orca_virtual_cam") {
  const gst = spawn("gst-launch-1.0", [
    "-q",
    "fdsrc", "!",
    `rawvideoparse`, `format=i420`, `width=${width}`, `height=${height}`, `framerate=${fps}/1`, "!",
    "videoconvert", "!",
    `video/x-raw,format=I420,width=${width},height=${height},framerate=${fps}/1`, "!",
    "pipewiresink", `stream-properties=${getCameraGstProps(nodeName)}`,
  ], { stdio: ["pipe", "ignore", "pipe"] });
  gst.stdin.on("error", () => {});
  gst.stderr.on("error", () => {});
  gst.stderr.resume();
  gst.on("error", () => {});
  return gst;
}

export async function handleMediaRoute(req, res, url) {
  const { pathname } = url;

  // --- Audio: Devices & Streams ---
  if (pathname === "/audio/devices" && req.method === "GET") {
    if (IS_WINDOWS) {
      const ps = await execCmd("powershell.exe", [
        "-NoProfile", "-Command",
        "Get-CimInstance Win32_SoundDevice | Select-Object Name,Status,DeviceID | ConvertTo-Json -Compress",
      ], 6000);
      let devices = [];
      try {
        const parsed = JSON.parse(ps.stdout || "[]");
        devices = Array.isArray(parsed) ? parsed : [parsed];
      } catch {}
      return sendJson(res, 200, {
        ok: true,
        platform: "win32",
        devices,
        sinks: [],
        sources: [],
        sinkInputs: [],
        sourceOutputs: [],
        virtualMicActive: false,
      });
    }
    const [sinks, sources, sinkInputs, sourceOutputs] = await Promise.all([
      execCmd("pactl", ["list", "sinks"], 5000),
      execCmd("pactl", ["list", "sources"], 5000),
      execCmd("pactl", ["list", "sink-inputs"], 5000),
      execCmd("pactl", ["list", "source-outputs"], 5000),
    ]);
    const parsedSinkInputs = parsePactlBlocks(sinkInputs.stdout).map((b) => ({
      id: b.id,
      app: b.props["application.name"] || b.props["node.name"] || "unknown",
      media: b.props["media.name"] || "",
      corked: b.corked === "yes",
      mute: b.mute === "yes",
      sink: b.sink,
      isDiscord: /discord/i.test(`${b.props["application.name"]} ${b.props["node.name"]}`),
    }));
    const parsedSourceOutputs = parsePactlBlocks(sourceOutputs.stdout).map((b) => ({
      id: b.id,
      app: b.props["application.name"] || b.props["node.name"] || "unknown",
      media: b.props["media.name"] || "",
      corked: b.corked === "yes",
      mute: b.mute === "yes",
      source: b.source,
      isDiscord: /discord/i.test(`${b.props["application.name"]} ${b.props["node.name"]}`),
    }));
    const parsedSinks = parsePactlBlocks(sinks.stdout).map((b) => ({
      id: b.id,
      name: b.name,
      description: b.description || b.props["device.description"] || b.name,
      state: b.state,
      mute: b.mute === "yes",
    }));
    const parsedSources = parsePactlBlocks(sources.stdout).map((b) => ({
      id: b.id,
      name: b.name,
      description: b.description || b.props["device.description"] || b.name,
      state: b.state,
      mute: b.mute === "yes",
      isMonitor: String(b.name || "").endsWith(".monitor"),
    }));
    return sendJson(res, 200, {
      ok: true,
      sinks: parsedSinks,
      sources: parsedSources,
      sinkInputs: parsedSinkInputs,
      sourceOutputs: parsedSourceOutputs,
      discordStreams: {
        playback: parsedSinkInputs.filter((x) => x.isDiscord),
        capture: parsedSourceOutputs.filter((x) => x.isDiscord),
      },
      virtualMicActive: VIRTUAL_MIC_MODULES.length > 0,
    });
  }

  if (pathname === "/audio/streams" && req.method === "GET") {
    const [sinks, sources] = await Promise.all([
      execCmd("pactl", ["list", "short", "sink-inputs"], 5000),
      execCmd("pactl", ["list", "short", "source-outputs"], 5000),
    ]);
    return sendJson(res, 200, { ok: true, sinkInputs: sinks.stdout, sourceOutputs: sources.stdout });
  }

  // --- Audio: Virtual Microphone ---
  if (pathname === "/audio/virtual-mic" && req.method === "GET") {
    return sendJson(res, 200, {
      ok: true,
      active: VIRTUAL_MIC_MODULES.length > 0,
      modules: VIRTUAL_MIC_MODULES,
      sink: "orca_mic_sink",
      source: "orca_virtual_mic",
    });
  }

  if (pathname === "/audio/virtual-mic/create" && req.method === "POST") {
    if (IS_WINDOWS) {
      return sendJson(res, 501, {
        ok: false,
        error: "Virtual microphone creation uses PipeWire on Linux. On Windows, install VB-Cable or a similar virtual audio device and route audio to it.",
      });
    }
    if (VIRTUAL_MIC_MODULES.length > 0) {
      return sendJson(res, 200, { ok: true, alreadyActive: true, modules: VIRTUAL_MIC_MODULES, sink: "orca_mic_sink", source: "orca_virtual_mic" });
    }
    const m1 = await execCmd("pactl", [
      "load-module", "module-null-sink",
      "sink_name=orca_mic_sink",
      "sink_properties=device.description=Orca_Mic_Sink",
    ]);
    if (!m1.ok) return sendJson(res, 500, { ok: false, error: m1.stderr || m1.error });
    const m2 = await execCmd("pactl", [
      "load-module", "module-remap-source",
      "master=orca_mic_sink.monitor",
      "source_name=orca_virtual_mic",
      "source_properties=device.description=Orca_Virtual_Mic",
    ]);
    if (!m2.ok) {
      await execCmd("pactl", ["unload-module", m1.stdout]);
      return sendJson(res, 500, { ok: false, error: m2.stderr || m2.error });
    }
    VIRTUAL_MIC_MODULES = [m2.stdout, m1.stdout];
    return sendJson(res, 200, { ok: true, modules: VIRTUAL_MIC_MODULES, sink: "orca_mic_sink", source: "orca_virtual_mic" });
  }

  if (pathname === "/audio/virtual-mic" && req.method === "DELETE") {
    for (const mod of VIRTUAL_MIC_MODULES) {
      await execCmd("pactl", ["unload-module", mod], 3000);
    }
    VIRTUAL_MIC_MODULES = [];
    return sendJson(res, 200, { ok: true, unloaded: true });
  }

  if (pathname === "/audio/virtual-mic/play" && req.method === "POST") {
    const body = await parseBody(req);
    const resolved = validatePathInside([AUDIO_DIR, DOWNLOAD_DIR, path.join(os.homedir(), "Descargas"), path.join(os.homedir(), "Música")], body.file);
    if (!fs.existsSync(resolved)) {
      throw new HttpError(404, "Audio file does not exist");
    }
    if (VIRTUAL_MIC_MODULES.length === 0) {
      throw new HttpError(409, "Virtual mic not active; call POST /audio/virtual-mic/create first");
    }
    const r = await execCmd("timeout", ["30", "ffmpeg", "-loglevel", "error", "-re", "-i", resolved, "-f", "pulse", "-device", "orca_mic_sink", "OrcaAudio"], 32000);
    return sendJson(res, r.ok ? 200 : 500, { ok: r.ok, playedTo: "orca_mic_sink", file: resolved, error: r.ok ? null : (r.stderr || r.error) });
  }

  if (pathname === "/audio/virtual-mic/tone" && req.method === "POST") {
    const body = await parseBody(req);
    const freq = Math.max(80, Math.min(Number(body.frequency || 440), 4000));
    const duration = Math.max(0.1, Math.min(Number(body.duration || 1.0), 10.0));
    const target = String(body.target || "orca_mic_sink").replace(/[^A-Za-z0-9_.-]/g, "");
    const wavFile = path.join(ensureDir(AUDIO_DIR), `tone-${Date.now()}.wav`);
    try {
      const gen = await execCmd("ffmpeg", [
        "-y", "-loglevel", "error",
        "-f", "lavfi", "-i", `sine=frequency=${freq}:duration=${duration}:sample_rate=48000`,
        wavFile,
      ], 8000);
      if (!gen.ok) return sendJson(res, 500, { ok: false, error: gen.stderr || gen.error });
      const play = await execCmd("timeout", [String(Math.ceil(duration) + 2), "pw-play", "--target", target, wavFile], (duration + 4) * 1000);
      return sendJson(res, play.ok ? 200 : 500, { ok: play.ok, frequency: freq, duration, target, error: play.ok ? null : play.stderr });
    } finally {
      try { fs.unlinkSync(wavFile); } catch {}
    }
  }

  if (pathname === "/audio/route" && req.method === "POST") {
    const body = await parseBody(req);
    const direction = body.direction === "output" ? "output" : "input";
    const streamId = String(body.streamId || "").trim();
    const device = String(body.device || "").trim();
    if (!/^\d+$/.test(streamId) || !/^[A-Za-z0-9_.:-]+$/.test(device)) {
      throw new HttpError(400, "Invalid streamId or device");
    }
    const subcmd = direction === "output" ? "move-sink-input" : "move-source-output";
    const r = await execCmd("pactl", [subcmd, streamId, device], 5000);
    return sendJson(res, r.ok ? 200 : 500, { ok: r.ok, direction, streamId, device, error: r.ok ? null : r.stderr });
  }

  if (pathname === "/audio/app-mute" && req.method === "POST") {
    const body = await parseBody(req);
    const streamId = String(body.streamId || "").trim();
    if (!/^\d+$/.test(streamId)) throw new HttpError(400, "Invalid streamId");
    const val = body.mute === "toggle" ? "toggle" : (body.mute ? "1" : "0");
    const r = await execCmd("pactl", ["set-sink-input-mute", streamId, val], 5000);
    return sendJson(res, r.ok ? 200 : 500, { ok: r.ok, streamId, mute: val, error: r.ok ? null : r.stderr });
  }

  if (pathname === "/audio/app-volume" && req.method === "POST") {
    const body = await parseBody(req);
    const streamId = String(body.streamId || "").trim();
    const pct = Math.max(0, Math.min(Number(body.volume ?? 100), 150));
    if (!/^\d+$/.test(streamId)) throw new HttpError(400, "Invalid streamId");
    const r = await execCmd("pactl", ["set-sink-input-volume", streamId, `${Math.round(pct)}%`], 5000);
    return sendJson(res, r.ok ? 200 : 500, { ok: r.ok, streamId, volume: Math.round(pct), error: r.ok ? null : r.stderr });
  }

  if (pathname === "/audio/record" && req.method === "POST") {
    const body = await parseBody(req);
    const seconds = Math.max(1, Math.min(Number(body.seconds || 3), 30));
    const format = body.format === "ogg" ? "ogg" : "wav";
    const target = body.target ? String(body.target).replace(/[^A-Za-z0-9_.:-]/g, "") : null;
    ensureDir(AUDIO_DIR);
    const wavFile = path.join(AUDIO_DIR, `rec-${Date.now()}.wav`);
    const pwArgs = [];
    if (target) pwArgs.push("--target", target);
    pwArgs.push(wavFile);
    await execCmd("timeout", [String(seconds + 0.5), "pw-record", ...pwArgs], (seconds + 4) * 1000);
    if (!fs.existsSync(wavFile) || fs.statSync(wavFile).size <= 44) {
      return sendJson(res, 500, { ok: false, error: "Audio capture produced empty file", file: wavFile });
    }
    let finalFile = wavFile;
    if (format === "ogg") {
      const oggFile = wavFile.replace(/\.wav$/, ".ogg");
      const conv = await execCmd("ffmpeg", [
        "-y", "-loglevel", "error",
        "-i", wavFile, "-ac", "1", "-ar", "48000", "-c:a", "libopus", "-b:a", "64k", oggFile,
      ], 10000);
      try { fs.unlinkSync(wavFile); } catch {}
      if (!conv.ok || !fs.existsSync(oggFile)) {
        return sendJson(res, 500, { ok: false, error: conv.stderr || "Opus transcode failed" });
      }
      finalFile = oggFile;
    }
    const analysis = await analyzeAudioWaveform(finalFile);
    const bytes = fs.statSync(finalFile).size;
    return sendJson(res, 200, { ok: true, file: finalFile, format, bytes, target, seconds, ...analysis });
  }

  if (pathname === "/audio/play" && req.method === "POST") {
    const body = await parseBody(req);
    const resolved = validatePathInside([AUDIO_DIR], body.file);
    if (!fs.existsSync(resolved)) {
      throw new HttpError(400, "Audio file must exist inside /tmp/sunbird-orca-audio/");
    }
    const target = body.target ? String(body.target).replace(/[^A-Za-z0-9_.:-]/g, "") : null;
    const args = ["15", "pw-play"];
    if (target) args.push("--target", target);
    args.push(resolved);
    const r = await execCmd("timeout", args, 17000);
    return sendJson(res, r.ok ? 200 : 500, { ok: r.ok, played: resolved, target, error: r.ok ? null : r.stderr });
  }

  if (pathname === "/audio/phoenix-prefs" && req.method === "GET") {
    const prefsPath = path.join(getPhoenixDataDir(), "device_prefs.json");
    if (!fs.existsSync(prefsPath)) return sendJson(res, 404, { ok: false, error: "device_prefs.json not found" });
    const raw = JSON.parse(fs.readFileSync(prefsPath, "utf8"));
    const safe = {};
    for (const [k, v] of Object.entries(raw)) {
      if (/token|secret|pass|auth|cookie|salt|restore|receipt/i.test(k)) continue;
      if (/^(desktop\.|libdiscord\.voice\.|channel_sidebar_width)/.test(k)) {
        try {
          safe[k] = typeof v === "string" && (v.startsWith("{") || v.startsWith("[")) ? JSON.parse(v) : v;
        } catch {
          safe[k] = v;
        }
      }
    }
    return sendJson(res, 200, { ok: true, prefs: safe });
  }

  // --- Video: Devices & Portal Camera Check ---
  if (pathname === "/video/devices" && req.method === "GET") {
    if (IS_WINDOWS) {
      const ff = await execCmd("ffmpeg", ["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"], 6000);
      return sendJson(res, 200, {
        ok: true,
        platform: "win32",
        devices: ff.stderr || ff.stdout,
        portalCameraPresent: false,
        pipewireVideoSources: [],
      });
    }
    const [v4l2, portal, dump] = await Promise.all([
      execCmd("v4l2-ctl", ["--list-devices"], 5000),
      execCmd("gdbus", [
        "call", "--session",
        "--dest", "org.freedesktop.portal.Desktop",
        "--object-path", "/org/freedesktop/portal/desktop",
        "--method", "org.freedesktop.DBus.Properties.Get",
        "org.freedesktop.portal.Camera", "IsCameraPresent",
      ], 4000),
      execCmd("pw-dump", [], 5000, 20 * 1024 * 1024),
    ]);
    let pipewireVideoSources = [];
    try {
      const objs = JSON.parse(dump.stdout);
      pipewireVideoSources = objs
        .filter((o) => o.type === "PipeWire:Interface:Node" && String(o.info?.props?.["media.class"] || "").startsWith("Video/Source"))
        .map((o) => ({
          id: o.id,
          serial: o.info?.props?.["object.serial"],
          name: o.info?.props?.["node.name"],
          description: o.info?.props?.["node.description"],
          mediaClass: o.info?.props?.["media.class"],
          mediaRole: o.info?.props?.["media.role"] || null,
          state: o.info?.state,
        }));
    } catch {}
    return sendJson(res, 200, {
      ok: true,
      devices: v4l2.stdout,
      v4l2Error: v4l2.ok ? null : v4l2.stderr,
      portalCameraPresent: portal.stdout.includes("true"),
      portalRaw: portal.stdout || portal.stderr,
      pipewireVideoSources,
    });
  }

  if (pathname === "/video/portal-camera" && req.method === "GET") {
    const portal = await execCmd("gdbus", [
      "call", "--session",
      "--dest", "org.freedesktop.portal.Desktop",
      "--object-path", "/org/freedesktop/portal/desktop",
      "--method", "org.freedesktop.DBus.Properties.Get",
      "org.freedesktop.portal.Camera", "IsCameraPresent",
    ], 4000);
    return sendJson(res, 200, {
      ok: true,
      isCameraPresent: portal.stdout.includes("true"),
      raw: portal.stdout || portal.stderr,
    });
  }

  // --- Video: User-Space PipeWire Virtual Camera (media.role=Camera) ---
  if (pathname === "/video/virtual-camera" && req.method === "GET") {
    const running = VIRTUAL_CAM_PROCS.length > 0 && VIRTUAL_CAM_PROCS.some((p) => p && !p.killed);
    return sendJson(res, 200, {
      ok: true,
      running,
      pid: running ? VIRTUAL_CAM_PROCS[VIRTUAL_CAM_PROCS.length - 1]?.pid : null,
      pids: running ? VIRTUAL_CAM_PROCS.map((p) => p.pid) : [],
      meta: running ? VIRTUAL_CAM_META : null,
    });
  }

  if (pathname === "/video/virtual-camera/start" && req.method === "POST") {
    if (IS_WINDOWS) {
      return sendJson(res, 501, {
        ok: false,
        error: "Virtual camera creation uses PipeWire on Linux. On Windows, use OBS Virtual Camera or a DirectShow virtual camera driver.",
      });
    }
    const body = await parseBody(req);
    const replace = body.replace !== false;
    const isRunning = VIRTUAL_CAM_PROCS.length > 0 && VIRTUAL_CAM_PROCS.some((p) => p && !p.killed);
    if (isRunning && !replace) {
      return sendJson(res, 200, { ok: true, alreadyRunning: true, pid: VIRTUAL_CAM_PROCS[VIRTUAL_CAM_PROCS.length - 1]?.pid, meta: VIRTUAL_CAM_META });
    }
    if (isRunning) stopVirtualCamSync();

    const mode = String(body.mode || "pattern").toLowerCase();
    const width = Math.max(160, Math.min(Number(body.width || 1280), 1920));
    const height = Math.max(120, Math.min(Number(body.height || 720), 1080));
    const fps = Math.max(1, Math.min(Number(body.fps || 30), 60));
    const pattern = String(body.pattern || "smpte").replace(/[^a-z0-9_-]/gi, "");

    let procs = [];
    if (mode === "pattern") {
      const gst = spawn("gst-launch-1.0", [
        "-q", "videotestsrc", "is-live=true", `pattern=${pattern}`, "!",
        `video/x-raw,format=I420,width=${width},height=${height},framerate=${fps}/1`, "!",
        "pipewiresink", `stream-properties=${getCameraGstProps()}`,
      ], { stdio: "ignore" });
      procs = [gst];
    } else if (mode === "text") {
      const text = String(body.text || "Orca Virtual Camera").replace(/[:'\\]/g, " ").slice(0, 120);
      const bg = String(body.bg || "#1e1f22").replace(/[^#a-zA-Z0-9]/g, "");
      const fg = String(body.fg || "white").replace(/[^#a-zA-Z0-9]/g, "");
      const ff = spawn("ffmpeg", [
        "-loglevel", "error", "-re",
        "-f", "lavfi", "-i", `color=c=${bg}:s=${width}x${height}:r=${fps}`,
        "-vf", `drawtext=text='${text}':fontcolor=${fg}:fontsize=${Math.max(18, Math.round(height / 14))}:x=(w-text_w)/2:y=(h-text_h)/2`,
        "-f", "rawvideo", "-pix_fmt", "yuv420p", "-",
      ], { stdio: ["ignore", "pipe", "ignore"] });
      const gst = spawnPipewireSinkFromFd(width, height, fps);
      ff.stdout.on("error", () => {});
      ff.on("error", () => {});
      ff.stdout.pipe(gst.stdin);
      procs = [ff, gst];
    } else if (mode === "image" || mode === "video") {
      const resolved = validatePathInside(ALLOWED_MEDIA_READ_DIRS, body.file);
      if (!fs.existsSync(resolved)) throw new HttpError(404, "Media file not found");
      const loopArgs = mode === "image" ? ["-loop", "1"] : (body.loop === false ? [] : ["-stream_loop", "-1"]);
      const ff = spawn("ffmpeg", [
        "-loglevel", "error", "-re", ...loopArgs, "-i", resolved,
        "-vf", `scale=${width}:${height}:force_original_aspect_ratio=decrease,pad=${width}:${height}:(ow-iw)/2:(oh-ih)/2`,
        "-r", String(fps), "-f", "rawvideo", "-pix_fmt", "yuv420p", "-",
      ], { stdio: ["ignore", "pipe", "ignore"] });
      const gst = spawnPipewireSinkFromFd(width, height, fps);
      ff.stdout.on("error", () => {});
      ff.on("error", () => {});
      ff.stdout.pipe(gst.stdin);
      procs = [ff, gst];
      if (mode === "video" && body.withAudio && VIRTUAL_MIC_MODULES.length > 0) {
        const ffAud = spawn("ffmpeg", [
          "-loglevel", "error", "-re", ...loopArgs, "-i", resolved,
          "-vn", "-f", "pulse", "-device", "orca_mic_sink", "OrcaVideoAudio",
        ], { stdio: "ignore" });
        ffAud.on("error", () => {});
        procs.push(ffAud);
      }
    } else if (mode === "screen" || mode === "window") {
      ensureDir(VIDEO_DIR);
      const gst = spawnPipewireSinkFromFd(width, height, fps);
      procs = [gst];
      const frameFlag = mode === "window" ? "-a" : "-f";
      const tmpPng = path.join(VIDEO_DIR, "live-screen.png");
      const frameBytes = Math.floor(width * height * 1.5);
      let lastRaw = Buffer.alloc(frameBytes, 16);
      const intervalMs = Math.max(150, Math.round(1000 / Math.min(fps, 6)));
      let active = true;
      const tick = async () => {
        if (!active || gst.killed || !gst.stdin.writable) return;
        const shot = await execCmd("spectacle", [frameFlag, "-b", "-n", "-o", tmpPng], 2000);
        if (shot.ok && fs.existsSync(tmpPng)) {
          const rawOut = await new Promise((resolve) => {
            const chunks = [];
            const c = spawn("ffmpeg", [
              "-loglevel", "error", "-i", tmpPng,
              "-vf", `scale=${width}:${height}:force_original_aspect_ratio=decrease,pad=${width}:${height}:(ow-iw)/2:(oh-ih)/2`,
              "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "yuv420p", "-",
            ], { stdio: ["ignore", "pipe", "ignore"] });
            c.stdout.on("data", (d) => chunks.push(d));
            c.on("close", () => resolve(Buffer.concat(chunks)));
            c.on("error", () => resolve(null));
          });
          if (rawOut && rawOut.length === frameBytes) lastRaw = rawOut;
        }
        try {
          if (gst.stdin.writable) gst.stdin.write(lastRaw);
        } catch {}
        if (active && !gst.killed) VIRTUAL_CAM_TIMER = setTimeout(tick, intervalMs);
      };
      gst.on("exit", () => { active = false; });
      tick();
    } else {
      throw new HttpError(400, "Unsupported mode; use pattern|text|image|video|screen|window");
    }

    const meta = { mode, width, height, fps, pattern: mode === "pattern" ? pattern : undefined, nodeName: "orca_virtual_cam", mediaRole: "Camera", startedAt: Date.now() };
    VIRTUAL_CAM_PROCS = procs;
    VIRTUAL_CAM_META = meta;
    const primary = procs[procs.length - 1];
    primary.on("exit", () => {
      if (VIRTUAL_CAM_PROCS === procs) stopVirtualCamSync();
    });

    await new Promise((r) => setTimeout(r, 600));
    const running = VIRTUAL_CAM_PROCS === procs && !primary.killed && primary.exitCode === null;
    return sendJson(res, running ? 200 : 500, { ok: running, pid: running ? primary.pid : null, meta });
  }

  if (pathname === "/video/virtual-camera" && req.method === "DELETE") {
    stopVirtualCamSync();
    return sendJson(res, 200, { ok: true, stopped: true });
  }

  // --- Video: Live Frame Capture from PipeWire Video/Source (for AI vision & E2E verification) ---
  if (pathname === "/video/capture-frame" && req.method === "POST") {
    const body = await parseBody(req);
    const width = Math.max(160, Math.min(Number(body.width || VIRTUAL_CAM_META?.width || 640), 1920));
    const height = Math.max(120, Math.min(Number(body.height || VIRTUAL_CAM_META?.height || 360), 1080));
    ensureDir(VIDEO_DIR);
    const rawFile = path.join(VIDEO_DIR, `frame-${Date.now()}.i420`);
    const pngFile = rawFile.replace(/\.i420$/, ".png");
    try {
      const cap = await execCmd("timeout", [
        "5", "gst-launch-1.0", "-q",
        "pipewiresrc", "do-timestamp=true", "num-buffers=1", "!",
        `video/x-raw,format=I420,width=${width},height=${height}`, "!",
        "filesink", `location=${rawFile}`,
      ], 7000);
      const rawBytes = fs.existsSync(rawFile) ? fs.statSync(rawFile).size : 0;
      const expectedBytes = Math.floor(width * height * 1.5);
      if (rawBytes < expectedBytes) {
        return sendJson(res, 500, { ok: false, error: cap.stderr || "No frame received from PipeWire video source", rawBytes, expectedBytes });
      }
      const enc = await execCmd("ffmpeg", [
        "-y", "-loglevel", "error",
        "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", `${width}x${height}`,
        "-i", rawFile, "-frames:v", "1", pngFile,
      ], 6000);
      if (!enc.ok || !fs.existsSync(pngFile)) {
        return sendJson(res, 500, { ok: false, error: enc.stderr || "PNG encode failed" });
      }
      return sendJson(res, 200, { ok: true, file: pngFile, bytes: fs.statSync(pngFile).size, rawBytes, width, height });
    } finally {
      try { fs.unlinkSync(rawFile); } catch {}
    }
  }

  // --- Video: Screenshot (Linux spectacle / Windows PowerShell System.Drawing) ---
  if (pathname === "/video/screenshot" && req.method === "POST") {
    const body = await parseBody(req);
    ensureDir(VIDEO_DIR);
    const outFile = path.join(VIDEO_DIR, `shot-${Date.now()}.png`);
    if (IS_WINDOWS) {
      const escapedOut = outFile.replace(/'/g, "''");
      const psScript = [
        "Add-Type -AssemblyName System.Windows.Forms,System.Drawing",
        "$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds",
        "$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height",
        "$g = [System.Drawing.Graphics]::FromImage($bmp)",
        "$g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)",
        `$bmp.Save('${escapedOut}', [System.Drawing.Imaging.ImageFormat]::Png)`,
        "$g.Dispose(); $bmp.Dispose()",
      ].join("; ");
      const r = await execCmd("powershell.exe", ["-NoProfile", "-Command", psScript], 10000);
      const exists = fs.existsSync(outFile);
      const bytes = exists ? fs.statSync(outFile).size : 0;
      return sendJson(res, exists && bytes > 0 ? 200 : 500, { ok: exists && bytes > 0, file: outFile, bytes, error: r.ok ? null : (r.stderr || "Screenshot failed") });
    }
    const flag = body.mode === "activewindow" ? "-a" : (body.mode === "windowundercursor" ? "-u" : "-f");
    let r = null;
    for (let attempt = 0; attempt < 2; attempt++) {
      r = await execCmd("spectacle", [flag, "-b", "-n", "-o", outFile], 8000);
      if (fs.existsSync(outFile) && fs.statSync(outFile).size > 0) break;
      await new Promise((res2) => setTimeout(res2, 350));
    }
    const exists = fs.existsSync(outFile);
    const bytes = exists ? fs.statSync(outFile).size : 0;
    return sendJson(res, exists && bytes > 0 ? 200 : 500, { ok: exists && bytes > 0, file: outFile, bytes, error: r?.ok ? null : (r?.stderr || "Screenshot failed") });
  }

  // --- Video: Wayland xdg-desktop-portal ScreenCast (60 FPS GPU-accelerated) ---
  if (pathname === "/video/screencast" && req.method === "GET") {
    const running = Boolean(SCREENCAST_PROC && !SCREENCAST_PROC.killed && SCREENCAST_PROC.exitCode === null);
    const tokenFile = path.join(CONFIG_DIR, "screencast.token");
    return sendJson(res, 200, {
      ok: true,
      running,
      pid: running ? SCREENCAST_PROC.pid : null,
      hasRestoreToken: fs.existsSync(tokenFile),
      meta: running ? SCREENCAST_META : null,
      scriptAvailable: !IS_WINDOWS && fs.existsSync(SCREENCAST_SCRIPT),
    });
  }

  if (pathname === "/video/screencast/start" && req.method === "POST") {
    if (IS_WINDOWS) {
      return sendJson(res, 501, {
        ok: false,
        error: "Wayland xdg-desktop-portal ScreenCast is Linux-only. On Windows, use POST /video/screenshot for captures or OBS/Windows Graphics Capture for continuous streaming.",
      });
    }
    if (!fs.existsSync(SCREENCAST_SCRIPT)) {
      throw new HttpError(500, "screencast-portal.py helper missing");
    }
    stopScreencastSync();
    const body = await parseBody(req);
    const sourceType = body.sourceType === "window" ? "2" : "1"; // 1=MONITOR, 2=WINDOW
    const child = spawn(getPythonBin(), [SCREENCAST_SCRIPT, "--source-type", sourceType], {
      stdio: ["ignore", "pipe", "pipe"],
    });
    SCREENCAST_PROC = child;
    SCREENCAST_META = { sourceType: body.sourceType === "window" ? "window" : "monitor", startedAt: Date.now() };
    child.on("exit", () => {
      if (SCREENCAST_PROC === child) {
        SCREENCAST_PROC = null;
        SCREENCAST_META = null;
      }
    });
    return sendJson(res, 200, {
      ok: true,
      pid: child.pid,
      note: "Portal ScreenCast requested. Approve the KDE dialog on first run (persist_mode=2 saves a restore token for future reuse).",
      meta: SCREENCAST_META,
    });
  }

  if (pathname === "/video/screencast" && req.method === "DELETE") {
    stopScreencastSync();
    return sendJson(res, 200, { ok: true, stopped: true });
  }

  return false;
}
