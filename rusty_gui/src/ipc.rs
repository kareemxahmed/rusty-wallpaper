// E3-lite IPC client. Runs on a background thread; never touches Slint state.
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

fn pipe_path() -> String {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".to_string());
    format!(r"\\.\pipe\RustyWallpaper-{}", user)
}

/// The engine is this same exe, started with the hidden `--engine` flag.
fn engine_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

fn ensure_engine() {
    let path = engine_exe();
    if path.exists() {
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW | DETACHED_PROCESS-safe: no console window for the engine.
            let _ = Command::new(path).arg("--engine").creation_flags(0x0800_0000).spawn();
        }
    }
}

/// Asks the running engine to quit (runs this exe with `--engine --quit`, no console window).
pub fn quit_engine() {
    let path = engine_exe();
    if path.exists() {
        use std::os::windows::process::CommandExt;
        let _ = Command::new(path).arg("--engine").arg("--quit").creation_flags(0x0800_0000).spawn();
    }
}

fn send_once(line: &str) -> Result<Value, String> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(pipe_path())
        .map_err(|e| format!("pipe unavailable: {}", e))?;
    let mut file = file;
    writeln!(file, "{}", line).map_err(|e| format!("write failed: {}", e))?;
    file.flush().map_err(|e| format!("flush failed: {}", e))?;
    let mut reader = BufReader::new(file);
    let mut response = String::new();
    reader
        .read_line(&mut response)
        .map_err(|e| format!("read failed: {}", e))?;
    serde_json::from_str(&response).map_err(|e| format!("bad response: {}", e))
}

pub fn request(cmd: &str, path: Option<&str>, scaling: Option<&str>) -> Result<Value, String> {
    let mut object = serde_json::Map::new();
    object.insert("v".into(), json!(1));
    object.insert("cmd".into(), json!(cmd));
    if let Some(p) = path {
        object.insert("path".into(), json!(p));
    }
    if cmd == "set_wallpaper" {
        let ext = path
            .and_then(|p| std::path::Path::new(p).extension().map(|e| e.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        let is_video = matches!(
            ext.as_str(),
            "mp4" | "m4v" | "mov" | "mkv" | "webm" | "avi" | "wmv" | "asf" | "3gp" | "mpg" | "mpeg" | "ts" | "m2ts"
        );
        object.insert("kind".into(), json!(if is_video { "video" } else { "image" }));
    }
    if let Some(s) = scaling {
        object.insert("scaling".into(), json!(s));
    }
    let line = Value::Object(object).to_string();

    if let Ok(value) = send_once(&line) {
        return Ok(value);
    }
    ensure_engine();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut last = String::new();
    while Instant::now() < deadline {
        match send_once(&line) {
            Ok(value) => return Ok(value),
            Err(e) => last = e,
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(last)
}

pub fn error_message(response: &Value) -> Option<String> {
    let error = response.get("error")?;
    let code = error.get("code")?.as_str()?;
    let message = error.get("message")?.as_str()?;
    Some(format!("{}: {}", code, message))
}

/// Frame rate and render quality. Reads (None, None) or sets either one.
/// Returns (fps, quality) where quality is 2 = high, 1 = medium, 3 = low.
pub fn perf_options(fps: Option<u32>, quality: Option<u32>) -> Result<(u32, u32), String> {
    let mut object = serde_json::Map::new();
    object.insert("v".into(), json!(1));
    if fps.is_some() || quality.is_some() {
        object.insert("cmd".into(), json!("set_options"));
        if let Some(v) = fps {
            object.insert("fps_cap".into(), json!(v));
        }
        if let Some(v) = quality {
            object.insert("quality".into(), json!(v));
        }
    } else {
        object.insert("cmd".into(), json!("get_options"));
    }
    let line = Value::Object(object).to_string();
    let mut response = send_or_start(&line)?;
    let stale = is_stale(&response);
    if stale {
        let _ = send_once(&json!({"v": 1, "cmd": "shutdown"}).to_string());
        let gone_by = Instant::now() + Duration::from_secs(4);
        while Instant::now() < gone_by && send_once(&json!({"v": 1, "cmd": "get_state"}).to_string()).is_ok() {
            std::thread::sleep(Duration::from_millis(200));
        }
        std::thread::sleep(Duration::from_millis(500));
        response = send_or_start(&line)?;
    }
    if let Some(message) = error_message(&response) {
        return Err(message);
    }
    let state = response.get("state").ok_or("no state in response")?;
    let f = state.get("fps").and_then(|v| v.as_u64()).unwrap_or(30) as u32;
    let q = state.get("quality").and_then(|v| v.as_u64()).unwrap_or(2) as u32;
    Ok((f, q))
}

/// get_options / set_options. Returns (start_with_windows, pause_on_fullscreen).
pub fn options(set_autostart: Option<bool>, set_auto_pause: Option<bool>) -> Result<(bool, bool), String> {
    let mut object = serde_json::Map::new();
    object.insert("v".into(), json!(1));
    if set_autostart.is_some() || set_auto_pause.is_some() {
        object.insert("cmd".into(), json!("set_options"));
        if let Some(v) = set_autostart {
            object.insert("start_with_windows".into(), json!(v));
        }
        if let Some(v) = set_auto_pause {
            object.insert("auto_pause".into(), json!(v));
        }
    } else {
        object.insert("cmd".into(), json!("get_options"));
    }
    let line = Value::Object(object).to_string();
    let mut response = send_or_start(&line)?;
    // An older engine (still running from a previous version) doesn't know
    // these commands: shut it down, start the engine next to this GUI, retry once.
    // The new engine restores the saved wallpaper by itself.
    let stale = is_stale(&response);
    if stale {
        let _ = send_once(&json!({"v": 1, "cmd": "shutdown"}).to_string());
        let gone_by = Instant::now() + Duration::from_secs(4);
        while Instant::now() < gone_by && send_once(&json!({"v": 1, "cmd": "get_state"}).to_string()).is_ok() {
            std::thread::sleep(Duration::from_millis(200));
        }
        std::thread::sleep(Duration::from_millis(500));
        response = send_or_start(&line)?;
    }
    if let Some(message) = error_message(&response) {
        return Err(message);
    }
    let state = response.get("state").ok_or("no state in response")?;
    let autostart = state.get("autostart").and_then(|v| v.as_bool()).unwrap_or(false);
    let auto_pause = state.get("auto_pause").and_then(|v| v.as_bool()).unwrap_or(true);
    Ok((autostart, auto_pause))
}

/// Live numbers for the Diagnostics page. An older engine that doesn't know
/// the command is replaced, like for the settings.
pub fn diagnostics() -> Result<Value, String> {
    let line = json!({"v": 1, "cmd": "get_diagnostics"}).to_string();
    let mut response = send_or_start(&line)?;
    if is_stale(&response) || response.get("diag").is_none() && error_message(&response).is_none() {
        let _ = send_once(&json!({"v": 1, "cmd": "shutdown"}).to_string());
        let gone_by = Instant::now() + Duration::from_secs(4);
        while Instant::now() < gone_by && send_once(&json!({"v": 1, "cmd": "get_state"}).to_string()).is_ok() {
            std::thread::sleep(Duration::from_millis(200));
        }
        std::thread::sleep(Duration::from_millis(500));
        response = send_or_start(&line)?;
    }
    if let Some(message) = error_message(&response) {
        return Err(message);
    }
    response.get("diag").cloned().ok_or_else(|| "no diagnostics in response".to_string())
}

/// Reads the whole saved state (for the newer Settings rows).
pub fn get_state() -> Result<Value, String> {
    let line = json!({"v": 1, "cmd": "get_options"}).to_string();
    let response = send_or_start(&line)?;
    if let Some(message) = error_message(&response) {
        return Err(message);
    }
    response.get("state").cloned().ok_or_else(|| "no state in response".to_string())
}

/// Sets one option by its engine key (pause_battery, pause_maximized, scale_mode) and returns the new state.
pub fn set_option(key: &str, value: Value) -> Result<Value, String> {
    let mut object = serde_json::Map::new();
    object.insert("v".into(), json!(1));
    object.insert("cmd".into(), json!("set_options"));
    object.insert(key.into(), value);
    let response = send_or_start(&Value::Object(object).to_string())?;
    if let Some(message) = error_message(&response) {
        return Err(message);
    }
    get_state()
}

/// An engine from an older version either rejects the command or answers
/// without the newer fields (fps/quality). Both mean: replace it.
fn is_stale(response: &Value) -> bool {
    if let Some(m) = error_message(response) {
        return m.contains("unknown command");
    }
    if response.get("diag").is_some() {
        return false;
    }
    match response.get("state") {
        Some(st) => st.get("fps").is_none() || st.get("quality").is_none(),
        None => false,
    }
}

fn send_or_start(line: &str) -> Result<Value, String> {
    match send_once(line) {
        Ok(v) => Ok(v),
        Err(_) => {
            ensure_engine();
            let deadline = Instant::now() + Duration::from_secs(4);
            loop {
                match send_once(line) {
                    Ok(v) => return Ok(v),
                    Err(e) => {
                        if Instant::now() >= deadline {
                            return Err(e);
                        }
                        std::thread::sleep(Duration::from_millis(150));
                    }
                }
            }
        }
    }
}
