import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFile, execFileSync } from "node:child_process";

export const PLATFORM = process.platform;
export const ARCH = process.arch;
export const IS_WINDOWS = PLATFORM === "win32";
export const IS_LINUX = PLATFORM === "linux";
export const IS_MACOS = PLATFORM === "darwin";

export const REPO_ROOT = path.resolve(import.meta.dirname, "..");

export function getConfigDir() {
  if (process.env.SUNBIRD_ORCA_CONFIG_DIR) {
    return path.resolve(process.env.SUNBIRD_ORCA_CONFIG_DIR);
  }
  if (IS_WINDOWS) {
    const appData = process.env.APPDATA || path.join(os.homedir(), "AppData", "Roaming");
    return path.join(appData, "sunbird-orca");
  }
  const xdg = process.env.XDG_CONFIG_HOME || path.join(os.homedir(), ".config");
  return path.join(xdg, "sunbird-orca");
}

export function getTempDir(subdir) {
  if (IS_LINUX) {
    return `/tmp/${subdir}`;
  }
  return path.join(os.tmpdir(), subdir);
}

export function getPhoenixDataDir() {
  if (process.env.DISCORD_PHOENIX_DATA_DIR) {
    return path.resolve(process.env.DISCORD_PHOENIX_DATA_DIR);
  }
  if (IS_WINDOWS) {
    const localAppData = process.env.LOCALAPPDATA || path.join(os.homedir(), "AppData", "Local");
    return path.join(localAppData, "discord-phoenix");
  }
  const xdgData = process.env.XDG_DATA_HOME || path.join(os.homedir(), ".local", "share");
  return path.join(xdgData, "discord-phoenix");
}

export function getAllowedUserDirs() {
  const home = os.homedir();
  const candidates = [
    path.join(home, "Downloads"),
    path.join(home, "Descargas"),
    path.join(home, "Pictures"),
    path.join(home, "Imágenes"),
    path.join(home, "Documents"),
    path.join(home, "Documentos"),
    path.join(home, "Videos"),
    path.join(home, "Vídeos"),
    path.join(home, "Music"),
    path.join(home, "Música"),
    REPO_ROOT,
  ];
  return [...new Set(candidates)];
}

export function getOrcaBin() {
  if (process.env.ORCA_BIN) return process.env.ORCA_BIN;
  if (IS_WINDOWS) {
    const localAppData = process.env.LOCALAPPDATA || path.join(os.homedir(), "AppData", "Local");
    const candidates = [
      path.join(localAppData, "orca", "orca.cmd"),
      path.join(localAppData, "orca", "orca.exe"),
      path.join(os.homedir(), ".config", "orca", "windows-orca-cli-shim", "orca.cmd"),
    ];
    for (const c of candidates) {
      if (fs.existsSync(c)) return c;
    }
    return "orca.exe";
  }
  const linuxShim = path.join(os.homedir(), ".config", "orca", "linux-orca-cli-shim", "orca");
  if (fs.existsSync(linuxShim)) return linuxShim;
  return "orca";
}

export function getDefaultOrcaCwd() {
  if (process.env.ORCA_CWD) return process.env.ORCA_CWD;
  return fs.existsSync(REPO_ROOT) ? REPO_ROOT : os.homedir();
}

export const CONFIG_DIR = getConfigDir();
export const TOKEN_PATH = path.join(CONFIG_DIR, "bridge.token");
export const AUDIO_DIR = getTempDir("sunbird-orca-audio");
export const VIDEO_DIR = getTempDir("sunbird-orca-video");
export const DOWNLOAD_DIR = getTempDir("sunbird-orca-downloads");
export const ORCA_BIN = getOrcaBin();
export const SCREENCAST_SCRIPT = path.join(REPO_ROOT, "scripts", "screencast-portal.py");

export function protectSecretFile(filePath) {
  if (IS_WINDOWS) {
    try {
      const user = process.env.USERNAME || os.userInfo().username;
      if (user) {
        execFileSync("icacls", [filePath, "/inheritance:r", "/grant:r", `${user}:(R,W)`], {
          stdio: "ignore",
          windowsHide: true,
        });
      }
    } catch {
      // Best-effort ACL restriction on Windows
    }
    return;
  }
  try {
    fs.chmodSync(filePath, 0o600);
  } catch {}
}

export function normalizePathForCompare(p) {
  const resolved = path.resolve(p);
  return IS_WINDOWS ? resolved.toLowerCase() : resolved;
}

export function isPathInside(baseDir, targetPath) {
  const base = normalizePathForCompare(baseDir);
  const target = normalizePathForCompare(targetPath);
  return target === base || target.startsWith(base + path.sep);
}

export function execTool(bin, args, timeout = 10000, maxBuffer = 8 * 1024 * 1024) {
  return new Promise((resolve) => {
    execFile(bin, args, { timeout, maxBuffer, windowsHide: true }, (err, stdout, stderr) => {
      resolve({
        ok: !err,
        code: err ? (err.code ?? 1) : 0,
        stdout: (stdout || "").trim(),
        stderr: (stderr || "").trim(),
        error: err ? err.message : null,
      });
    });
  });
}

export function getPythonBin() {
  return IS_WINDOWS ? "python" : "python3";
}

export async function getPlatformCapabilities() {
  const checks = [
    ["ffmpeg", ["-version"]],
    ["ffprobe", ["-version"]],
  ];
  if (IS_LINUX) {
    checks.push(
      ["pactl", ["--version"]],
      ["pw-record", ["--version"]],
      ["pw-play", ["--version"]],
      ["gst-launch-1.0", ["--version"]],
      ["spectacle", ["--version"]],
      ["python3", ["--version"]],
    );
  } else if (IS_WINDOWS) {
    checks.push(
      ["powershell.exe", ["-NoProfile", "-Command", "$PSVersionTable.PSVersion.ToString()"]],
      ["python", ["--version"]],
    );
  }

  const tools = {};
  await Promise.all(
    checks.map(async ([name, args]) => {
      const r = await execTool(name, args, 3000);
      tools[name] = r.ok;
    }),
  );

  return {
    platform: PLATFORM,
    arch: ARCH,
    nodeVersion: process.version,
    configDir: CONFIG_DIR,
    audioDir: AUDIO_DIR,
    videoDir: VIDEO_DIR,
    downloadDir: DOWNLOAD_DIR,
    tools,
    features: {
      virtualMic: IS_LINUX ? tools["pactl"] : false,
      virtualCamera: IS_LINUX ? tools["gst-launch-1.0"] : false,
      screenshot: IS_LINUX ? tools["spectacle"] : IS_WINDOWS ? tools["powershell.exe"] : false,
      screencastPortal: IS_LINUX ? tools["python3"] && fs.existsSync(SCREENCAST_SCRIPT) : false,
      audioRecord: IS_LINUX ? tools["pw-record"] : IS_WINDOWS ? tools["ffmpeg"] : false,
    },
  };
}
