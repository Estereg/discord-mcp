use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use rand::RngCore;
use serde::Serialize;

pub const BRIDGE_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const HOST: &str = "127.0.0.1";

pub fn bridge_port() -> u16 {
    env::var("ORCA_BRIDGE_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(7842)
}

pub fn bridge_base_url() -> String {
    let configured = env::var("SUNBIRD_ORCA_BRIDGE").unwrap_or_default();
    let fallback = format!("http://{HOST}:{}", bridge_port());
    let candidate = configured.trim().trim_end_matches('/');
    if candidate.is_empty() || !is_loopback_http_url(candidate) {
        fallback
    } else {
        candidate.to_owned()
    }
}

fn is_loopback_http_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    if host != HOST && host != "localhost" {
        return false;
    }
    match port {
        None => true,
        Some(port) => {
            !port.is_empty()
                && port.bytes().all(|b| b.is_ascii_digit())
                && port.parse::<u16>().is_ok()
        }
    }
}

pub fn home_dir() -> PathBuf {
    if cfg!(windows) {
        env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    } else {
        env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

pub fn config_dir() -> PathBuf {
    if let Ok(custom) = env::var("SUNBIRD_ORCA_CONFIG_DIR") {
        if !custom.trim().is_empty() {
            return PathBuf::from(custom);
        }
    }
    if cfg!(windows) {
        let base = env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join("AppData").join("Roaming"));
        base.join("sunbird-orca")
    } else {
        let base = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join(".config"));
        base.join("sunbird-orca")
    }
}

pub fn token_path() -> PathBuf {
    config_dir().join("bridge.token")
}

pub fn temp_subdir(name: &str) -> PathBuf {
    env::temp_dir().join(name)
}

pub fn audio_dir() -> PathBuf {
    temp_subdir("sunbird-orca-audio")
}

pub fn video_dir() -> PathBuf {
    temp_subdir("sunbird-orca-video")
}

pub fn download_dir() -> PathBuf {
    temp_subdir("sunbird-orca-downloads")
}

pub fn protect_secret_file(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(windows)]
    {
        if let Ok(user) = env::var("USERNAME") {
            let _ = Command::new("icacls")
                .args([
                    path.to_string_lossy().as_ref(),
                    "/inheritance:r",
                    "/grant:r",
                    &format!("{user}:(R,W)"),
                ])
                .output();
        }
    }
}

pub fn write_secret_file(path: &Path, content: &str) {
    let Some(parent) = path.parent() else { return };
    let _ = fs::create_dir_all(parent);
    let suffix = format!(".tmp-{}", rand::random::<u64>());
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("secret");
    let temp = parent.join(format!(".{name}{suffix}"));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let Ok(mut file) = options.open(&temp) else {
        return;
    };
    let write_res = file
        .write_all(content.as_bytes())
        .and_then(|_| file.sync_all());
    drop(file);
    if write_res.is_err() {
        let _ = fs::remove_file(&temp);
        return;
    }
    protect_secret_file(&temp);
    if fs::rename(&temp, path).is_err() {
        #[cfg(windows)]
        {
            let _ = fs::remove_file(path);
            let _ = fs::rename(&temp, path);
        }
        let _ = fs::remove_file(&temp);
    }
    protect_secret_file(path);
}

pub fn ensure_token() -> String {
    if let Ok(tok) = env::var("ORCA_BRIDGE_TOKEN") {
        let trimmed = tok.trim();
        if trimmed.len() >= 32 {
            return trimmed.to_owned();
        }
    }
    let dir = config_dir();
    let _ = fs::create_dir_all(&dir);
    let path = token_path();
    if let Ok(existing) = fs::read_to_string(&path) {
        let trimmed = existing.trim();
        if trimmed.len() >= 32 {
            protect_secret_file(&path);
            return trimmed.to_owned();
        }
    }
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    write_secret_file(&path, &format!("{token}\n"));
    token
}

pub fn allowed_user_dirs() -> Vec<PathBuf> {
    let home = home_dir();
    let mut dirs = vec![
        audio_dir(),
        video_dir(),
        download_dir(),
        home.join("Downloads"),
        home.join("Pictures"),
        home.join("Documents"),
        home.join("Videos"),
        home.join("Music"),
    ];
    if let Ok(cwd) = env::current_dir() {
        dirs.push(cwd);
    }
    #[cfg(target_os = "linux")]
    {
        let xdg = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("user-dirs.dirs");
        if let Ok(text) = fs::read_to_string(xdg) {
            for line in text.lines() {
                let line = line.trim();
                for key in [
                    "XDG_DOWNLOAD_DIR=",
                    "XDG_PICTURES_DIR=",
                    "XDG_DOCUMENTS_DIR=",
                    "XDG_VIDEOS_DIR=",
                    "XDG_MUSIC_DIR=",
                ] {
                    if let Some(rest) = line.strip_prefix(key) {
                        let unquoted = rest.trim_matches('"');
                        let expanded = if let Some(sub) = unquoted.strip_prefix("$HOME/") {
                            home.join(sub)
                        } else {
                            PathBuf::from(unquoted)
                        };
                        dirs.push(expanded);
                    }
                }
            }
        }
    }
    let mut seen = HashSet::new();
    dirs.into_iter()
        .filter(|d| seen.insert(d.clone()))
        .collect()
}

pub fn is_path_inside(base: &Path, target: &Path) -> bool {
    let norm = |p: &Path| {
        let s = p.to_string_lossy().to_string();
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s
        }
    };
    let b = norm(base);
    let t = norm(target);
    t == b || t.starts_with(&format!("{b}{}", std::path::MAIN_SEPARATOR))
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub fn validate_path_inside(allowed: &[PathBuf], raw_path: &str) -> Result<PathBuf, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("Missing file path".into());
    }
    let raw = PathBuf::from(trimmed);
    let abs = if raw.is_absolute() {
        raw
    } else {
        env::current_dir()
            .map_err(|e| format!("Failed to get current dir: {e}"))?
            .join(raw)
    };
    let resolved = if abs.exists() {
        fs::canonicalize(&abs).map_err(|e| format!("Failed to resolve path: {e}"))?
    } else {
        let lex = normalize_lexical(&abs);
        // Canonicalize the nearest existing ancestor to prevent symlink escapes
        let mut ancestor = lex.as_path();
        let mut tail = Vec::new();
        while !ancestor.exists() {
            if let Some(name) = ancestor.file_name() {
                tail.push(name.to_os_string());
            }
            match ancestor.parent() {
                Some(p) => ancestor = p,
                None => break,
            }
        }
        let mut base = if ancestor.exists() {
            fs::canonicalize(ancestor).unwrap_or_else(|_| ancestor.to_path_buf())
        } else {
            ancestor.to_path_buf()
        };
        for seg in tail.into_iter().rev() {
            base.push(seg);
        }
        base
    };
    let ok = allowed.iter().any(|dir| {
        let base = if dir.exists() {
            fs::canonicalize(dir).unwrap_or_else(|_| dir.clone())
        } else {
            normalize_lexical(dir)
        };
        is_path_inside(&base, &resolved)
    });
    if !ok {
        return Err("File path is outside allowed directories".into());
    }
    Ok(resolved)
}

pub fn is_snowflake(val: &str) -> bool {
    (15..=22).contains(&val.len()) && val.bytes().all(|b| b.is_ascii_digit())
}

#[derive(Serialize)]
pub struct PlatformCapabilities {
    pub platform: &'static str,
    pub arch: &'static str,
    pub bridge_version: &'static str,
    pub config_dir: String,
    pub audio_dir: String,
    pub video_dir: String,
    pub download_dir: String,
    pub tools: serde_json::Value,
}

fn check_tool(bin: &str, args: &[&str]) -> bool {
    Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn platform_capabilities() -> PlatformCapabilities {
    let tools = if cfg!(target_os = "linux") {
        serde_json::json!({
            "ffmpeg": check_tool("ffmpeg", &["-version"]),
            "ffprobe": check_tool("ffprobe", &["-version"]),
            "pactl": check_tool("pactl", &["--version"]),
            "pw-record": check_tool("pw-record", &["--version"]),
            "pw-play": check_tool("pw-play", &["--version"]),
            "gst-launch-1.0": check_tool("gst-launch-1.0", &["--version"]),
            "spectacle": check_tool("spectacle", &["--version"]),
        })
    } else {
        serde_json::json!({
            "ffmpeg": check_tool("ffmpeg", &["-version"]),
            "ffprobe": check_tool("ffprobe", &["-version"]),
            "powershell": check_tool("powershell.exe", &["-NoProfile", "-Command", "exit 0"]),
        })
    };
    PlatformCapabilities {
        platform: env::consts::OS,
        arch: env::consts::ARCH,
        bridge_version: BRIDGE_VERSION,
        config_dir: config_dir().to_string_lossy().into_owned(),
        audio_dir: audio_dir().to_string_lossy().into_owned(),
        video_dir: video_dir().to_string_lossy().into_owned(),
        download_dir: download_dir().to_string_lossy().into_owned(),
        tools,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snowflake_validation() {
        assert!(is_snowflake("123456789012345678"));
        assert!(!is_snowflake("1234"));
        assert!(!is_snowflake("123456789012345abc"));
    }

    #[test]
    fn bridge_url_rejects_remote_hosts() {
        assert!(is_loopback_http_url("http://127.0.0.1:7842"));
        assert!(is_loopback_http_url("http://localhost"));
        assert!(!is_loopback_http_url("https://127.0.0.1:7842"));
        assert!(!is_loopback_http_url("http://127.0.0.1:7842@evil.example"));
        assert!(!is_loopback_http_url("http://192.168.1.10:7842"));
    }

    #[test]
    fn path_boundary_rejects_escape() {
        let base = env::temp_dir().join("discord-mcp-boundary-test");
        assert!(is_path_inside(&base, &base.join("a.txt")));
        assert!(!is_path_inside(&base, &env::temp_dir().join("outside.txt")));
        let escape = base.join("..").join("..").join("etc").join("passwd");
        assert!(validate_path_inside(&[base], &escape.to_string_lossy()).is_err());
    }

    #[test]
    fn write_secret_file_creates_and_replaces() {
        let dir = env::temp_dir().join(format!("discord-mcp-secret-{}", rand::random::<u64>()));
        let path = dir.join("bridge.token");
        write_secret_file(&path, "first-secret\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), "first-secret\n");
        write_secret_file(&path, "second-secret\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), "second-secret\n");
        let _ = fs::remove_dir_all(&dir);
    }
}
