// v2.4: auto-pause for fullscreen apps, and the "Start with Windows" toggle.
use super::engine_log;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::UI::Shell::SHQueryUserNotificationState;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, IsZoomed, GWL_STYLE,
};

/// Set by the watcher; read by the video workers.
pub static VIDEO_PAUSED: AtomicBool = AtomicBool::new(false);
/// User option (tray menu). Default on.
pub static AUTO_PAUSE: AtomicBool = AtomicBool::new(true);
/// Lively-style options, off by default. Checked once a second by the watcher, no extra threads.
pub static PAUSE_BATTERY: AtomicBool = AtomicBool::new(false);
pub static PAUSE_MAXIMIZED: AtomicBool = AtomicBool::new(false);
/// Why the video is paused: 0 none, 1 fullscreen app, 2 battery, 3 maximized window.
pub static PAUSE_REASON: AtomicU32 = AtomicU32::new(0);

/// Diagnostics page: written by the video worker, read by get_diagnostics.
pub static SRC_W: AtomicU32 = AtomicU32::new(0);
pub static SRC_H: AtomicU32 = AtomicU32::new(0);
pub static DEC_W: AtomicU32 = AtomicU32::new(0);
pub static DEC_H: AtomicU32 = AtomicU32::new(0);
pub static FPS_X10: AtomicU32 = AtomicU32::new(0);
/// Highest private working set seen, in KB (sampled every second).
pub static PEAK_PRIV_KB: AtomicU32 = AtomicU32::new(0);

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: PCWSTR = w!("RustyWallpaperEngine");

pub fn autostart_enabled() -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_READ, &mut key).is_err() {
            return false;
        }
        let found = RegQueryValueExW(key, RUN_NAME, None, None, None, None).is_ok();
        let _ = RegCloseKey(key);
        found
    }
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        let r = RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_SET_VALUE, &mut key);
        if r.is_err() {
            return Err(format!("open Run key failed code={}", r.0));
        }
        let result = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let value = format!("\"{}\" --engine", exe.display());
            let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            let r = RegSetValueExW(key, RUN_NAME, None, REG_SZ, Some(bytes));
            if r.is_err() { Err(format!("set Run value failed code={}", r.0)) } else { Ok(()) }
        } else {
            let r = RegDeleteValueW(key, RUN_NAME);
            // not found is fine
            if r.is_err() && r.0 != 2 { Err(format!("delete Run value failed code={}", r.0)) } else { Ok(()) }
        };
        let _ = RegCloseKey(key);
        engine_log(&format!("start with Windows -> {} ({:?})", on, result));
        result
    }
}

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n.min(128)])
}

/// True when a fullscreen app/game (or screensaver / lock) is in front.
fn fullscreen_in_front() -> bool {
    unsafe {
        // Locked / screensaver / other session
        if let Ok(state) = SHQueryUserNotificationState() {
            // 1 = not present, 3 = D3D fullscreen, 4 = presentation mode
            if matches!(state.0, 1 | 3 | 4) {
                return true;
            }
        }
        let fg = GetForegroundWindow();
        if fg.0.is_null() || !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return false;
        }
        let class = class_of(fg);
        if matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "RustyEngineSurface"
                | "RustyEngineHiddenMessage" | "XamlExplorerHostIslandWindow" | "Windows.UI.Core.CoreWindow"
        ) {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == std::process::id() {
            return false;
        }
        let mut wr = RECT::default();
        if GetWindowRect(fg, &mut wr).is_err() {
            return false;
        }
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        let m = mi.rcMonitor;
        let covers = wr.left <= m.left && wr.top <= m.top && wr.right >= m.right && wr.bottom >= m.bottom;
        if !covers {
            return false;
        }
        // A normal maximized window with a title bar is not fullscreen
        // (it can cover the whole monitor when the taskbar auto-hides).
        let style = GetWindowLongPtrW(fg, GWL_STYLE) as u32;
        let has_caption = style & 0x00C0_0000 != 0;
        !(IsZoomed(fg).as_bool() && has_caption)
    }
}

/// True when the PC is running on battery (not plugged in) or Battery Saver is on.
fn on_battery() -> bool {
    #[repr(C)]
    #[derive(Default)]
    struct PowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemPowerStatus(status: *mut PowerStatus) -> i32;
    }
    let mut p = PowerStatus::default();
    // 0 = on battery, 1 = plugged in, 255 = unknown (desktop PC without battery)
    unsafe { GetSystemPowerStatus(&mut p) != 0 && (p.ac_line_status == 0 || p.system_status_flag == 1) }
}

/// True when a normal app window (not the desktop, taskbar or this program) is maximized in front.
fn maximized_in_front() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return false;
        }
        let class = class_of(fg);
        if matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "RustyEngineSurface"
                | "RustyEngineHiddenMessage" | "XamlExplorerHostIslandWindow" | "Windows.UI.Core.CoreWindow"
        ) {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == std::process::id() {
            return false;
        }
        IsZoomed(fg).as_bool()
    }
}

pub fn start_watcher() {
    std::thread::spawn(|| {
        let mut streak = 0u32;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(1000));
            super::note_mem();
            let reason = if AUTO_PAUSE.load(Ordering::Relaxed) && fullscreen_in_front() {
                1
            } else if PAUSE_BATTERY.load(Ordering::Relaxed) && on_battery() {
                2
            } else if PAUSE_MAXIMIZED.load(Ordering::Relaxed) && maximized_in_front() {
                3
            } else {
                0
            };
            let want = reason != 0;
            if want {
                PAUSE_REASON.store(reason, Ordering::Relaxed);
            }
            let cur = VIDEO_PAUSED.load(Ordering::Relaxed);
            if want == cur {
                streak = 0;
                continue;
            }
            // Debounce: same answer twice in a row (about 2 s) before switching.
            streak += 1;
            if streak >= 2 || (!want && !AUTO_PAUSE.load(Ordering::Relaxed) && !PAUSE_BATTERY.load(Ordering::Relaxed) && !PAUSE_MAXIMIZED.load(Ordering::Relaxed)) {
                streak = 0;
                VIDEO_PAUSED.store(want, Ordering::Relaxed);
                engine_log(match (want, reason) { (false, _) => "video resumed", (_, 2) => "video paused (on battery)", (_, 3) => "video paused (window maximized)", _ => "video paused (fullscreen app in front)" });
            }
        }
    });
}
