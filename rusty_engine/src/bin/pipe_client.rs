// Dev-only named-pipe client for E3-lite protocol tests. Not part of the engine exe.
#![allow(non_snake_case)]

use serde_json::Value;
use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::Duration;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess};

fn pipe_path() -> String {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".to_string());
    format!(r"\\.\pipe\RustyWallpaper-{}", user)
}

fn send(line: &str) -> Result<String, String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut file = loop {
        match OpenOptions::new().read(true).write(true).open(pipe_path()) {
            Ok(f) => break f,
            Err(e) => {
                if std::time::Instant::now() >= deadline {
                    return Err(format!("open pipe: {}", e));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };
    writeln!(file, "{}", line).map_err(|e| format!("write: {}", e))?;
    file.flush().map_err(|e| format!("flush: {}", e))?;
    let mut reader = BufReader::new(file);
    let mut response = String::new();
    reader
        .read_line(&mut response)
        .map_err(|e| format!("read: {}", e))?;
    Ok(response.trim().to_string())
}

#[repr(C)]
#[derive(Clone, Copy)]
union PdhValue {
    long_value: i32,
    double_value: f64,
    large_value: i64,
}
impl Default for PdhValue {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PdhCounterValue {
    status: u32,
    value: PdhValue,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PdhItem {
    name: windows::core::PWSTR,
    value: PdhCounterValue,
}
#[link(name = "pdh")]
extern "system" {
    fn PdhOpenQueryW(source: *const u16, user: usize, query: *mut *mut c_void) -> i32;
    fn PdhAddEnglishCounterW(
        query: *mut c_void,
        path: *const u16,
        user: usize,
        counter: *mut *mut c_void,
    ) -> i32;
    fn PdhCollectQueryData(query: *mut c_void) -> i32;
    fn PdhGetFormattedCounterArrayW(
        counter: *mut c_void,
        format: u32,
        size: *mut u32,
        count: *mut u32,
        buffer: *mut PdhItem,
    ) -> i32;
    fn PdhCloseQuery(query: *mut c_void) -> i32;
}

fn pdh_private_ws_mb() -> f64 {
    unsafe {
        let path: Vec<u16> = r"\Process(rusty_engine*)\Working Set - Private"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut query = std::ptr::null_mut();
        if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 {
            return 0.0;
        }
        let mut counter = std::ptr::null_mut();
        if PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) != 0 {
            PdhCloseQuery(query);
            return 0.0;
        }
        PdhCollectQueryData(query);
        std::thread::sleep(Duration::from_millis(200));
        PdhCollectQueryData(query);
        let mut size = 0u32;
        let mut count = 0u32;
        PdhGetFormattedCounterArrayW(counter, 512, &mut size, &mut count, std::ptr::null_mut());
        let cap = (size as usize / std::mem::size_of::<PdhItem>()).max(4);
        let mut items = vec![PdhItem::default(); cap];
        let mut size2 = (cap * std::mem::size_of::<PdhItem>()) as u32;
        let mut count2 = 0u32;
        let rc = PdhGetFormattedCounterArrayW(counter, 512, &mut size2, &mut count2, items.as_mut_ptr());
        let mut total = 0.0;
        if rc == 0 {
            for item in items.iter().take(count2 as usize) {
                total += item.value.value.double_value;
            }
        }
        PdhCloseQuery(query);
        total / 1048576.0
    }
}

fn memory_mb(pid: u32) -> String {
    unsafe {
        let handle = OpenProcess(
            windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        )
        .unwrap_or(HANDLE(std::ptr::null_mut()));
        let mut counters = PROCESS_MEMORY_COUNTERS_EX2::default();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        let ok = if !handle.0.is_null() {
            GetProcessMemoryInfo(
                handle,
                &mut counters as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
                counters.cb,
            )
            .is_ok()
        } else {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut counters as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
                counters.cb,
            )
            .is_ok()
        };
        if !ok {
            return "unavailable".to_string();
        }
        format!(
            "private_ws_mb={:.2} private_bytes_mb={:.2}",
            counters.PrivateWorkingSetSize as f64 / 1048576.0,
            counters.PrivateUsage as f64 / 1048576.0
        )
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    let mut request: Option<String> = None;
    let mut cmd: Option<String> = None;
    let mut path: Option<String> = None;
    let mut kind: Option<String> = None;
    let mut scaling: Option<String> = None;
    let mut leak: Vec<String> = Vec::new();
    let mut tray: Option<u32> = None;
    let mut tray_dblclick = false;
    let mut tray_single = false;
    let mut garbage = false;
    let mut oversized = false;
    while i < args.len() {
        match args[i].as_str() {
            "--garbage" => {
                garbage = true;
                i += 1;
            }
            "--oversized" => {
                oversized = true;
                i += 1;
            }
            "--tray" => {
                tray = args.get(i + 1).and_then(|v| v.parse().ok());
                i += 2;
            }
            "--tray-dblclick" => {
                tray_dblclick = true;
                i += 1;
            }
            "--tray-single" => {
                tray_single = true;
                i += 1;
            }
            "--request" => {
                request = args.get(i + 1).cloned();
                i += 2;
            }
            "--cmd" => {
                cmd = args.get(i + 1).cloned();
                i += 2;
            }
            "--path" => {
                path = args.get(i + 1).cloned();
                i += 2;
            }
            "--kind" => {
                kind = args.get(i + 1).cloned();
                i += 2;
            }
            "--scaling" => {
                scaling = args.get(i + 1).cloned();
                i += 2;
            }
            "--leak" => {
                while let Some(v) = args.get(i + 1) {
                    if v.starts_with("--") {
                        break;
                    }
                    leak.push(v.clone());
                    i += 1;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    if tray_dblclick || tray_single {
        unsafe {
            let hwnd = windows::Win32::UI::WindowsAndMessaging::FindWindowW(
                windows::core::w!("RustyEngineHiddenMessage"),
                None,
            )
            .unwrap_or_default();
            if hwnd.0.is_null() {
                eprintln!("TRAY hidden window not found");
                std::process::exit(4);
            }
            let mouse = if tray_dblclick {
                windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDBLCLK
            } else {
                windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONUP
            };
            let ok = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(hwnd),
                windows::Win32::UI::WindowsAndMessaging::WM_APP + 2,
                windows::Win32::Foundation::WPARAM(1),
                windows::Win32::Foundation::LPARAM(mouse as isize),
            );
            println!(
                "TRAY callback posted mouse={} ok={}",
                mouse,
                ok.is_ok() as u32
            );
            return;
        }
    }
    if let Some(id) = tray {
        unsafe {
            let hwnd = windows::Win32::UI::WindowsAndMessaging::FindWindowW(
                windows::core::w!("RustyEngineHiddenMessage"),
                None,
            )
            .unwrap_or_default();
            if hwnd.0.is_null() {
                eprintln!("TRAY hidden window not found");
                std::process::exit(4);
            }
            let ok = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(hwnd),
                windows::Win32::UI::WindowsAndMessaging::WM_COMMAND,
                windows::Win32::Foundation::WPARAM(id as usize),
                windows::Win32::Foundation::LPARAM(0),
            );
            println!("TRAY posted id={} ok={}", id, ok.is_ok() as u32);
        }
        return;
    }
    if garbage {
        request = Some("not json at all".to_string());
    }
    if oversized {
        request = Some(format!(
            "{{\"v\":1,\"cmd\":\"get_state\",\"pad\":\"{}\"}}",
            "x".repeat(70 * 1024)
        ));
    }
    if request.is_none() {
        if let Some(cmd) = cmd.clone() {
            let mut map = serde_json::Map::new();
            map.insert("v".into(), serde_json::json!(1));
            map.insert("cmd".into(), serde_json::json!(cmd));
            if let Some(p) = path {
                map.insert("path".into(), serde_json::json!(p));
            }
            if let Some(k) = kind {
                map.insert("kind".into(), serde_json::json!(k));
            }
            if let Some(s) = scaling {
                map.insert("scaling".into(), serde_json::json!(s));
            }
            request = Some(serde_json::Value::Object(map).to_string());
        }
    }
    if let Some(request) = request {
        match send(&request) {
            Ok(response) => println!("{}", response),
            Err(e) => {
                eprintln!("CLIENT {}", e);
                std::process::exit(4);
            }
        }
        return;
    }
    if !leak.is_empty() {
        let state = send(r#"{"v":1,"cmd":"get_state"}"#).unwrap_or_default();
        let pid = serde_json::from_str::<Value>(&state)
            .ok()
            .and_then(|v| v.get("state")?.get("pid")?.as_u64())
            .unwrap_or(0) as u32;
        for n in 1..=20u32 {
            let path = &leak[(n as usize - 1) % leak.len()];
            let req = format!(
                r#"{{"v":1,"cmd":"set_wallpaper","path":{},"kind":"image","scaling":"fill"}}"#,
                serde_json::to_string(path).unwrap()
            );
            let response = send(&req).unwrap_or_else(|e| format!("ERROR {}", e));
            if n == 1 || n == 10 || n == 20 {
                std::thread::sleep(Duration::from_millis(700));
                println!(
                    "LEAK call={} pid={} {} pdh_ws_mb={:.2} response={}",
                    n,
                    pid,
                    memory_mb(pid),
                    pdh_private_ws_mb(),
                    response
                );
            }
        }
        return;
    }
    eprintln!("usage: pipe_client --request <json> | --leak <img1> [img2 ...]");
    let _: Option<PathBuf> = None;
    let _: *mut c_void = std::ptr::null_mut();
}
