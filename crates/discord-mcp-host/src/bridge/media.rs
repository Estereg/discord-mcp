use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};
use tokio::process::Command;
use uuid::Uuid;

use crate::ai_runner::classify_file_kind_and_mime;
use crate::platform::{audio_dir, ensure_private_dir, strip_secret_env, video_dir};

use super::state::AppState;
use super::{now_ms, MAX_CMD_OUTPUT_BYTES};

pub(super) fn finish_cmd_checked(
    bin: &str,
    out_bytes: &[u8],
    err_bytes: &[u8],
    status: std::io::Result<std::process::ExitStatus>,
) -> Result<(String, String), String> {
    let status = status.map_err(|e| format!("{bin}: {e}"))?;
    let stdout = String::from_utf8_lossy(out_bytes).trim().to_owned();
    let stderr = String::from_utf8_lossy(err_bytes).trim().to_owned();
    if status.success() {
        Ok((stdout, stderr))
    } else {
        Err(if stderr.is_empty() {
            format!("{bin} exited with {:?}", status.code())
        } else {
            stderr
        })
    }
}

pub(super) async fn run_cmd(
    bin: &str,
    args: &[&str],
    timeout_ms: u64,
) -> Result<(String, String), String> {
    let mut cmd = Command::new(bin);
    crate::platform::strip_secret_env(&mut cmd);
    cmd.args(args)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("{bin}: {e}"))?;
    let stdout_pipe = child.stdout.take().expect("stdout piped");
    let stderr_pipe = child.stderr.take().expect("stderr piped");
    let work = async {
        let read_out = crate::platform::read_bounded_stream(stdout_pipe, MAX_CMD_OUTPUT_BYTES);
        let read_err = crate::platform::read_bounded_stream(stderr_pipe, MAX_CMD_OUTPUT_BYTES);
        tokio::join!(read_out, read_err, child.wait())
    };
    let (out_bytes, err_bytes, status) =
        tokio::time::timeout(Duration::from_millis(timeout_ms), work)
            .await
            .map_err(|_| format!("{bin} timed out"))?;
    finish_cmd_checked(bin, &out_bytes, &err_bytes, status)
}

pub(super) async fn audio_devices_handler() -> Json<Value> {
    #[cfg(target_os = "linux")]
    {
        let (sinks, sources) = tokio::join!(
            run_cmd("pactl", &["list", "short", "sinks"], 4000),
            run_cmd("pactl", &["list", "short", "sources"], 4000),
        );
        Json(json!({
            "ok": true,
            "platform": "linux",
            "sinks": sinks.ok().map(|o| o.0),
            "sources": sources.ok().map(|o| o.0),
        }))
    }
    #[cfg(windows)]
    {
        let out = run_cmd(
            "powershell.exe",
            &[
                "-NoProfile",
                "-Command",
                "Get-CimInstance Win32_SoundDevice | Select-Object Name,Status | ConvertTo-Json",
            ],
            6000,
        )
        .await
        .ok()
        .map(|o| o.0);
        Json(json!({ "ok": true, "platform": "windows", "devices": out }))
    }
    #[cfg(target_os = "macos")]
    {
        let out = run_cmd("system_profiler", &["SPAudioDataType", "-json"], 6000)
            .await
            .ok()
            .map(|o| o.0);
        Json(json!({ "ok": true, "platform": "macos", "devices": out }))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        Json(json!({ "ok": true, "platform": std::env::consts::OS, "devices": Value::Null }))
    }
}

#[cfg(target_os = "linux")]
pub(super) async fn list_video_devices_in(dir: &std::path::Path) -> Vec<String> {
    let mut devs = Vec::new();
    if let Ok(mut rd) = tokio::fs::read_dir(dir).await {
        while let Ok(Some(entry)) = rd.next_entry().await {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("video") {
                devs.push(name);
            }
        }
    }
    devs
}

pub(super) async fn video_devices_handler() -> Json<Value> {
    #[cfg(target_os = "linux")]
    {
        let devs = list_video_devices_in(std::path::Path::new("/dev")).await;
        Json(json!({ "ok": true, "platform": "linux", "v4l2": devs }))
    }
    #[cfg(windows)]
    {
        let out = run_cmd(
            "powershell.exe",
            &["-NoProfile", "-Command", "Get-PnpDevice -Class Camera -Status OK | Select-Object FriendlyName | ConvertTo-Json"],
            6000,
        )
        .await
        .ok()
        .map(|o| o.0);
        Json(json!({ "ok": true, "platform": "windows", "cameras": out }))
    }
    #[cfg(target_os = "macos")]
    {
        let out = run_cmd("system_profiler", &["SPCameraDataType", "-json"], 6000)
            .await
            .ok()
            .map(|o| o.0);
        Json(json!({ "ok": true, "platform": "macos", "cameras": out }))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        Json(json!({ "ok": true, "platform": std::env::consts::OS, "cameras": Value::Null }))
    }
}

pub(super) async fn screenshot_handler(
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let mode = body
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("fullscreen");
    let dir = video_dir();
    let _ = tokio::task::spawn_blocking({
        let dir = dir.clone();
        move || ensure_private_dir(&dir)
    })
    .await;
    let out_file: PathBuf = dir.join(format!("shot-{}-{}.png", now_ms(), Uuid::new_v4().simple()));
    let out_str = out_file.to_string_lossy().into_owned();

    #[cfg(target_os = "linux")]
    let res = {
        let spectacle_flag = match mode {
            "activewindow" => "-a",
            "windowundercursor" => "-u",
            _ => "-f",
        };
        let mut last_err = run_gui_cmd(
            "spectacle",
            &["-b", "-n", spectacle_flag, "-o", &out_str],
            10_000,
        )
        .await;
        if last_err.is_err() && mode == "fullscreen" {
            last_err = run_gui_cmd("grim", &[&out_str], 10_000).await;
        }
        if last_err.is_err() {
            let gnome_args: Vec<&str> = if mode == "activewindow" {
                vec!["-w", "-f", &out_str]
            } else {
                vec!["-f", &out_str]
            };
            last_err = run_gui_cmd("gnome-screenshot", &gnome_args, 10_000).await;
        }
        if last_err.is_err() {
            let scrot_args: Vec<&str> = if mode == "activewindow" {
                vec!["-u", &out_str]
            } else {
                vec![&out_str]
            };
            last_err = run_gui_cmd("scrot", &scrot_args, 10_000).await;
        }
        last_err
    };
    #[cfg(windows)]
    let res = {
        let ps = format!(
            "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
             $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; \
             $bmp=New-Object System.Drawing.Bitmap($b.Width,$b.Height); \
             $g=[System.Drawing.Graphics]::FromImage($bmp); \
             $g.CopyFromScreen($b.Location,[System.Drawing.Point]::Empty,$b.Size); \
             $bmp.Save('{}',[System.Drawing.Imaging.ImageFormat]::Png);",
            out_str.replace('\'', "''")
        );
        run_cmd("powershell.exe", &["-NoProfile", "-Command", &ps], 10_000).await
    };
    #[cfg(target_os = "macos")]
    let res = {
        let mut args = vec!["-x"];
        if mode == "activewindow" || mode == "windowundercursor" {
            args.push("-w");
        }
        args.push(&out_str);
        run_cmd("screencapture", &args, 10_000).await
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let res: Result<(String, String), String> =
        Err("Desktop screenshots are not supported on this platform".into());

    match res {
        Ok(_) => Ok(Json(json!({ "ok": true, "file": out_str, "mode": mode }))),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e })),
        )),
    }
}

pub(super) async fn audio_record_handler(
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let seconds = body
        .get("seconds")
        .and_then(Value::as_u64)
        .unwrap_or(3)
        .clamp(1, 30);
    let format = match body.get("format").and_then(Value::as_str).unwrap_or("wav") {
        "ogg" => "ogg",
        _ => "wav",
    };
    let target = body
        .get("target")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if target.starts_with('-')
        || target.len() > 256
        || target.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Invalid audio target" })),
        ));
    }
    #[cfg(windows)]
    if target.contains(':') {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Invalid DirectShow audio target" })),
        ));
    }
    let dir = audio_dir();
    let _ = tokio::task::spawn_blocking({
        let dir = dir.clone();
        move || ensure_private_dir(&dir)
    })
    .await;
    let out_file = dir.join(format!(
        "rec-{}-{}.{format}",
        now_ms(),
        Uuid::new_v4().simple()
    ));
    let out_str = out_file.to_string_lossy().into_owned();
    let secs_str = seconds.to_string();

    #[cfg(target_os = "linux")]
    let res = {
        let input = if target.is_empty() { "default" } else { target };
        let mut args = vec!["-y", "-f", "pulse", "-i", input, "-t", &secs_str];
        if format == "ogg" {
            args.extend(["-c:a", "libopus"]);
        }
        args.push(&out_str);
        run_cmd("ffmpeg", &args, (seconds + 5) * 1000).await
    };
    #[cfg(windows)]
    let res = if !target.is_empty() {
        let dshow_input = format!("audio={target}");
        let mut args = vec!["-y", "-f", "dshow", "-i", &dshow_input, "-t", &secs_str];
        if format == "ogg" {
            args.extend(["-c:a", "libopus"]);
        }
        args.push(&out_str);
        run_cmd("ffmpeg", &args, (seconds + 5) * 1000).await
    } else {
        Err("Specify a Windows DirectShow audio device in target".into())
    };
    #[cfg(target_os = "macos")]
    let res = {
        let input = if target.is_empty() {
            ":0".to_owned()
        } else if target.starts_with(':') {
            target.to_owned()
        } else {
            format!(":{target}")
        };
        let mut args = vec!["-y", "-f", "avfoundation", "-i", &input, "-t", &secs_str];
        if format == "ogg" {
            args.extend(["-c:a", "libopus"]);
        }
        args.push(&out_str);
        run_cmd("ffmpeg", &args, (seconds + 5) * 1000).await
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let res: Result<(String, String), String> = {
        let _ = (&secs_str, &out_str);
        Err("Audio recording is not supported on this platform".into())
    };
    match res {
        Ok(_) => Ok(Json(
            json!({ "ok": true, "file": out_str, "seconds": seconds, "format": format }),
        )),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e })),
        )),
    }
}

pub(super) async fn virtual_mic_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let inner = state.inner.lock().await;
    Json(
        json!({ "ok": true, "active": inner.virtual_mic_id.is_some(), "module_id": inner.virtual_mic_id }),
    )
}

pub(super) async fn virtual_mic_create(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = state;
        Err((
            StatusCode::NOT_IMPLEMENTED,
            Json(
                json!({ "ok": false, "error": "Virtual microphone creation requires Linux PulseAudio/PipeWire" }),
            ),
        ))
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(existing) = state.inner.lock().await.virtual_mic_id.clone() {
            return Ok(Json(json!({
                "ok": true,
                "module_id": existing,
                "already_active": true,
            })));
        }
        let (id, _) = run_cmd(
            "pactl",
            &[
                "load-module",
                "module-null-sink",
                "sink_name=discord_mcp_mic",
                // PulseAudio would hold the sound back for two seconds.
                "norewinds=1",
                "sink_properties=device.description=DiscordMCP_VirtualMic",
            ],
            5000,
        )
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "ok": false, "error": e })),
            )
        })?;
        let mut inner = state.inner.lock().await;
        inner.virtual_mic_id = Some(id.clone());
        Ok(Json(json!({ "ok": true, "module_id": id })))
    }
}

pub(super) async fn virtual_mic_stop(State(state): State<Arc<AppState>>) -> Json<Value> {
    let mod_id = { state.inner.lock().await.virtual_mic_id.take() };
    if let Some(id) = mod_id {
        if id.bytes().all(|b| b.is_ascii_digit()) {
            let _ = run_cmd("pactl", &["unload-module", &id], 5000).await;
        }
    }
    Json(json!({ "ok": true }))
}

#[cfg(target_os = "linux")]
pub(super) fn apply_linux_gui_env(cmd: &mut Command) {
    let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let has_x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
    if !has_wayland {
        if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
        {
            if let Ok(entries) = std::fs::read_dir(&runtime_dir) {
                let mut socks: Vec<String> = entries
                    .flatten()
                    .filter_map(|e| {
                        let name = e.file_name().to_string_lossy().into_owned();
                        if name.starts_with("wayland-") && !name.ends_with(".lock") {
                            Some(name)
                        } else {
                            None
                        }
                    })
                    .collect();
                socks.sort();
                if let Some(sock) = socks.first() {
                    cmd.env("WAYLAND_DISPLAY", sock);
                }
            }
        }
    }
    if !has_x11 {
        if let Ok(entries) = std::fs::read_dir("/tmp/.X11-unix") {
            let mut displays: Vec<u32> = entries
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    name.strip_prefix('X')?.parse::<u32>().ok()
                })
                .collect();
            displays.sort_unstable();
            if let Some(num) = displays.first() {
                cmd.env("DISPLAY", format!(":{num}"));
            }
        }
    }
}

#[cfg(target_os = "linux")]
async fn run_gui_cmd(
    bin: &str,
    args: &[&str],
    timeout_ms: u64,
) -> Result<(String, String), String> {
    let mut cmd = Command::new(bin);
    crate::platform::strip_secret_env(&mut cmd);
    apply_linux_gui_env(&mut cmd);
    cmd.args(args)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("{bin}: {e}"))?;
    let stdout_pipe = child.stdout.take().expect("stdout piped");
    let stderr_pipe = child.stderr.take().expect("stderr piped");
    let work = async {
        let read_out = crate::platform::read_bounded_stream(stdout_pipe, MAX_CMD_OUTPUT_BYTES);
        let read_err = crate::platform::read_bounded_stream(stderr_pipe, MAX_CMD_OUTPUT_BYTES);
        tokio::join!(read_out, read_err, child.wait())
    };
    let (out_bytes, err_bytes, status) =
        tokio::time::timeout(Duration::from_millis(timeout_ms), work)
            .await
            .map_err(|_| format!("{bin} timed out"))?;
    finish_cmd_checked(bin, &out_bytes, &err_bytes, status)
}

#[cfg(target_os = "linux")]
pub(super) async fn pick_files_linux_with_timeout(
    title: &str,
    multiple: bool,
    timeout: Duration,
) -> Result<Option<Vec<String>>, String> {
    use std::os::unix::process::ExitStatusExt;
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    // Try native desktop file pickers in order: kdialog (KDE), zenity (GTK), yad, qarma.
    let candidates: Vec<(&str, Vec<String>)> = vec![
        (
            "kdialog",
            if multiple {
                vec![
                    "--title".into(),
                    title.to_owned(),
                    "--getopenfilename".into(),
                    home.clone(),
                    "--multiple".into(),
                    "--separate-output".into(),
                ]
            } else {
                vec![
                    "--title".into(),
                    title.to_owned(),
                    "--getopenfilename".into(),
                    home.clone(),
                ]
            },
        ),
        (
            "zenity",
            if multiple {
                vec![
                    "--file-selection".into(),
                    "--multiple".into(),
                    "--separator=\n".into(),
                    format!("--title={title}"),
                ]
            } else {
                vec!["--file-selection".into(), format!("--title={title}")]
            },
        ),
        (
            "yad",
            if multiple {
                vec![
                    "--file".into(),
                    "--multiple".into(),
                    "--separator=\n".into(),
                    format!("--title={title}"),
                ]
            } else {
                vec!["--file".into(), format!("--title={title}")]
            },
        ),
        (
            "qarma",
            if multiple {
                vec![
                    "--file-selection".into(),
                    "--multiple".into(),
                    "--separator=\n".into(),
                    format!("--title={title}"),
                ]
            } else {
                vec!["--file-selection".into(), format!("--title={title}")]
            },
        ),
    ];
    let mut last_err = String::new();
    for (bin, args) in candidates {
        let mut cmd = Command::new(bin);
        cmd.args(&args)
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        strip_secret_env(&mut cmd);
        apply_linux_gui_env(&mut cmd);
        match tokio::time::timeout(timeout, cmd.output()).await {
            Ok(Ok(out)) => {
                if out.status.success() {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    let paths: Vec<String> = stdout
                        .lines()
                        .map(|l| l.trim_end_matches('\r'))
                        .filter(|l| !l.trim().is_empty())
                        .map(str::to_owned)
                        .collect();
                    return Ok(if paths.is_empty() { None } else { Some(paths) });
                }
                // Exit code 1 means the user cancelled the dialog.
                if out.status.code() == Some(1) {
                    return Ok(None);
                }
                let stderr = String::from_utf8_lossy(&out.stderr);
                let stderr = stderr.trim();
                last_err = if let Some(sig) = out.status.signal() {
                    format!("{bin} terminated by signal {sig}: {stderr}")
                } else {
                    format!("{bin} exited with {:?}: {stderr}", out.status.code())
                };
            }
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(Err(e)) => last_err = format!("{bin}: {e}"),
            Err(_) => return Err("File picker timed out".into()),
        }
    }
    Err(if last_err.is_empty() {
        "No native file picker found (install kdialog or zenity)".into()
    } else {
        last_err
    })
}

pub(super) async fn pick_files_handler(
    Json(body): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let multiple = body
        .get("multiple")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let picked_paths: Result<Option<Vec<String>>, String> = async {
        #[cfg(target_os = "linux")]
        {
            let title: String = body
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Upload a File")
                .chars()
                .filter(|c| !c.is_control())
                .take(120)
                .collect();
            let title = if title.is_empty() {
                "Upload a File".to_owned()
            } else {
                title
            };
            pick_files_linux_with_timeout(&title, multiple, Duration::from_secs(180)).await
        }
        #[cfg(target_os = "macos")]
        {
            let script = if multiple {
                "set chosen to choose file with multiple selections allowed\nset out to \"\"\nrepeat with f in chosen\nset out to out & POSIX path of f & linefeed\nend repeat\nreturn out"
            } else {
                "POSIX path of (choose file)"
            };
            let mut cmd = Command::new("osascript");
            cmd.args(["-e", script])
                .stdin(Stdio::null())
                .kill_on_drop(true);
            strip_secret_env(&mut cmd);
            let out = tokio::time::timeout(Duration::from_secs(180), cmd.output())
            .await
            .map_err(|_| "File picker timed out".to_owned())?
            .map_err(|e| format!("osascript: {e}"))?;
            if !out.status.success() {
                return Ok(None);
            }
            let stdout = String::from_utf8_lossy(&out.stdout);
            let paths: Vec<String> = stdout
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_owned)
                .collect();
            Ok(if paths.is_empty() { None } else { Some(paths) })
        }
        #[cfg(windows)]
        {
            let multi = if multiple { "$true" } else { "$false" };
            let ps = format!(
                "Add-Type -AssemblyName System.Windows.Forms; \
                 $d = New-Object System.Windows.Forms.OpenFileDialog; \
                 $d.Multiselect = {multi}; \
                 if ($d.ShowDialog() -eq 'OK') {{ $d.FileNames -join \"`n\" }}"
            );
            let mut cmd = Command::new("powershell.exe");
            cmd.args(["-NoProfile", "-STA", "-Command", &ps])
                .stdin(Stdio::null())
                .kill_on_drop(true);
            strip_secret_env(&mut cmd);
            let out = tokio::time::timeout(Duration::from_secs(180), cmd.output())
            .await
            .map_err(|_| "File picker timed out".to_owned())?
            .map_err(|e| format!("powershell.exe: {e}"))?;
            if !out.status.success() {
                return Ok(None);
            }
            let stdout = String::from_utf8_lossy(&out.stdout);
            let paths: Vec<String> = stdout
                .lines()
                .map(|l| l.trim_end_matches('\r'))
                .filter(|l| !l.trim().is_empty())
                .map(str::to_owned)
                .collect();
            Ok(if paths.is_empty() { None } else { Some(paths) })
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        {
            let _ = multiple;
            Err("Native file picker is not supported on this platform".to_owned())
        }
    }
    .await;

    match picked_paths {
        Ok(None) => Ok(Json(json!({ "ok": true, "cancelled": true, "files": [] }))),
        Ok(Some(paths)) => {
            let mut files = Vec::new();
            for raw in paths {
                let p = PathBuf::from(&raw);
                let Ok(meta) = tokio::fs::metadata(&p).await else {
                    continue;
                };
                if !meta.is_file() {
                    continue;
                }
                let name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_owned();
                let (kind, mime) = classify_file_kind_and_mime(&p);
                files.push(json!({
                    "path": raw,
                    "name": name,
                    "size": meta.len(),
                    "kind": kind,
                    "mime": mime,
                }));
            }
            Ok(Json(
                json!({ "ok": true, "cancelled": false, "files": files }),
            ))
        }
        Err(err) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": err })),
        )),
    }
}
