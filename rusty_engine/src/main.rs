// Rusty Wallpaper engine E1: tray, single instance, still image behind icons.
// Never changes Windows wallpaper settings. Standalone surfaces only.
#![allow(non_snake_case)]

mod video;
mod system;

use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, PCWSTR, PWSTR};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::Foundation::{
    COLORREF, ERROR_ALREADY_EXISTS, FILETIME, HANDLE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT,
    SIZE, WPARAM,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_SINGLETHREADED, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_SCALING_STRETCH, IDXGIDevice1, IDXGIDevice3, IDXGIFactory2,
    IDXGISwapChain1, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EndPaint,
    EnumDisplayMonitors, GetClipBox, GetDC, GetDCEx, GetMonitorInfoW, GetPixel, GetStockObject,
    GetUpdateRect, ReleaseDC, SelectObject, SetStretchBltMode, StretchDIBits, ValidateRect,
    BITMAPINFO, BITMAPINFOHEADER, BLACK_BRUSH, BLENDFUNCTION, DIB_RGB_COLORS, GET_DCX_FLAGS,
    HBRUSH, HGDIOBJ, HALFTONE, MONITORINFO, SRCCOPY,
};
use windows::Win32::Graphics::Imaging::{
    IWICImagingFactory, CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, WICRect,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::ProcessStatus::{
    EnumProcessModules, GetProcessMemoryInfo, GetModuleFileNameExW, PROCESS_MEMORY_COUNTERS,
    PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThreadId, GetProcessHandleCount, GetProcessTimes, GetThreadTimes,
    OpenThread,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NOTIFYICONDATAW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    UpdateLayeredWindow, ULW_OPAQUE, WS_EX_LAYERED, LWA_ALPHA, SetLayeredWindowAttributes,
    MsgWaitForMultipleObjects, QS_ALLINPUT,
    FindWindowExW, FindWindowW, GA_PARENT, GetAncestor, GetClassNameW, GetCursorPos, GetMessageW,
    GetParent, GetSystemMetrics, GetWindow, GetWindowLongPtrW, GetWindowRect, LoadIconW, MF_STRING,
    PeekMessageW, PM_REMOVE,
    PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SendMessageTimeoutW, SetForegroundWindow,
    SetParent, SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage, WNDCLASSW,
    HWND_BOTTOM, HWND_TOP, GetWindowThreadProcessId, IDI_APPLICATION, IsIconic, IsWindowVisible,
    TPM_LEFTALIGN, TPM_RETURNCMD,
    SetMenuDefaultItem, WM_APP, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_NULL, WM_PAINT, WM_QUIT,
    WM_RBUTTONUP, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
    GW_CHILD, GW_HWNDNEXT, GWL_EXSTYLE, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SMTO_ABORTIFHUNG,
    MSG, SW_RESTORE, SW_SHOW,
};

// ---------------- raw FFI: PDH counters and Toolhelp snapshots ----------------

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
struct PdhFmtCounterValue {
    c_status: u32,
    value: PdhValue,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PdhFmtCounterValueItemW {
    sz_name: PWSTR,
    fmt_value: PdhFmtCounterValue,
}
#[link(name = "pdh")]
extern "system" {
    fn PdhOpenQueryW(data_source: *const u16, user_data: usize, query: *mut *mut c_void) -> i32;
    fn PdhAddEnglishCounterW(
        query: *mut c_void,
        path: *const u16,
        user_data: usize,
        counter: *mut *mut c_void,
    ) -> i32;
    fn PdhCollectQueryData(query: *mut c_void) -> i32;
    fn PdhGetFormattedCounterArrayW(
        counter: *mut c_void,
        format: u32,
        size: *mut u32,
        count: *mut u32,
        buffer: *mut PdhFmtCounterValueItemW,
    ) -> i32;
    fn PdhCloseQuery(query: *mut c_void) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ThreadEntry32 {
    dw_size: u32,
    cnt_usage: u32,
    th32_thread_id: u32,
    th32_owner_process_id: u32,
    tp_base_pri: i32,
    tp_delta_pri: i32,
    dw_flags: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}
#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(attributes: *const c_void, initial_owner: i32, name: *const u16) -> *mut c_void;
    fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> *mut c_void;
    fn Thread32First(snapshot: *mut c_void, entry: *mut ThreadEntry32) -> i32;
    fn Thread32Next(snapshot: *mut c_void, entry: *mut ThreadEntry32) -> i32;
    fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn CreateNamedPipeW(
        name: *const u16,
        open_mode: u32,
        pipe_mode: u32,
        max_instances: u32,
        out_buffer: u32,
        in_buffer: u32,
        default_timeout: u32,
        security: *const SecurityAttributes,
    ) -> *mut c_void;
    fn ConnectNamedPipe(pipe: *mut c_void, overlapped: *mut c_void) -> i32;
    fn DisconnectNamedPipe(pipe: *mut c_void) -> i32;
    fn OpenProcessToken(process: *mut c_void, desired: u32, token: *mut *mut c_void) -> i32;
    fn GetTokenInformation(
        token: *mut c_void,
        class: u32,
        info: *mut c_void,
        length: u32,
        returned: *mut u32,
    ) -> i32;
    fn ReadFile(
        file: *mut c_void,
        buffer: *mut u8,
        bytes: u32,
        read: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    fn WriteFile(
        file: *mut c_void,
        buffer: *const u8,
        bytes: u32,
        written: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
}
#[repr(C)]
struct SecurityAttributes {
    length: u32,
    security_descriptor: *mut c_void,
    inherit_handle: i32,
}
#[link(name = "advapi32")]
extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        sddl: *const u16,
        revision: u32,
        descriptor: *mut *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn LocalFree(handle: *mut c_void) -> *mut c_void;
    fn ConvertSidToStringSidW(sid: *mut c_void, string_sid: *mut PWSTR) -> i32;
}

#[repr(C)]
struct SidAndAttributes {
    sid: *mut c_void,
    attributes: u32,
}
#[repr(C)]
struct TokenUser {
    user: SidAndAttributes,
}

// ---------------- constants and state ----------------

const HIDDEN_CLASS: PCWSTR = w!("RustyEngineHiddenMessage");
const SURFACE_CLASS: PCWSTR = w!("RustyEngineSurface");
const MUTEX_NAME: &str = "RustyWallpaperEngineSingleInstance";
const MUTEX_W: PCWSTR = w!("RustyWallpaperEngineSingleInstance");
const WM_APP_QUIT: u32 = WM_APP + 1;
const WM_APP_TRAY: u32 = WM_APP + 2;
const WM_APP_IPC: u32 = WM_APP + 3;
const TRAY_ID: u32 = 1;
const IPC_LINE_LIMIT: usize = 64 * 1024;

static VERBOSE: AtomicBool = AtomicBool::new(false);
static ABOVE_DEFVIEW: AtomicBool = AtomicBool::new(false);
static NO_PARENT: AtomicBool = AtomicBool::new(false);
static NO_TRANSPARENT: AtomicBool = AtomicBool::new(false);
static WORKERW_PARENT: AtomicBool = AtomicBool::new(false);
static TOP_BEHIND: AtomicBool = AtomicBool::new(false);
static DEFVIEW_PARENT: AtomicBool = AtomicBool::new(false);
static TOP_AFTER_DEFVIEW: AtomicBool = AtomicBool::new(false);
static NO_LAYERED: AtomicBool = AtomicBool::new(false);
static SWAP_MODE: AtomicU32 = AtomicU32::new(2); // 0=tiny 64x64, 1=half, 2=full monitor size
static WARP: AtomicBool = AtomicBool::new(true); // stills: your own logs show WARP = ~6 MB vs hardware GPU = 13-20 MB private WS. Video always uses the hardware GPU (needed for hardware decode).
static TRIM: AtomicBool = AtomicBool::new(false);
static VIDEO_FPS: AtomicU32 = AtomicU32::new(30);
static MINPATH: AtomicBool = AtomicBool::new(false);
static DRAW_PROGMAN_DC: AtomicBool = AtomicBool::new(false);
static PAINT_COUNT: AtomicU32 = AtomicU32::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
macro_rules! vprintln {
    ($($arg:tt)*) => {
        if VERBOSE.load(Ordering::Relaxed) {
            println!($($arg)*);
        }
    };
}
static MAIN_TID: AtomicU32 = AtomicU32::new(0);
static START_PROCS: Mutex<Vec<ProcSample>> = Mutex::new(Vec::new());
static IPC_QUEUE: Mutex<VecDeque<IpcRequest>> = Mutex::new(VecDeque::new());
static HIDDEN_PTR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static APP_STATE: Mutex<AppState> = Mutex::new(AppState::new());
static ENGINE_PID: AtomicU32 = AtomicU32::new(0);
static GUI_FOCUSED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Serialize, Deserialize)]
struct AppState {
    v: u32,
    path: Option<String>,
    scaling: String,
    pid: u32,
    #[serde(default)]
    kind: String,
    #[serde(default = "default_true")]
    auto_pause: bool,
    #[serde(default)]
    autostart: bool,
    #[serde(default = "default_fps")]
    fps: u32,
    #[serde(default = "default_quality")]
    quality: u32,
    #[serde(default)]
    pause_battery: bool,
    #[serde(default)]
    pause_maximized: bool,
    #[serde(default = "default_scale_mode")]
    scale_mode: String,
}
fn default_scale_mode() -> String { "fill".to_string() }
fn default_fps() -> u32 { 30 }
fn default_quality() -> u32 { 2 }
fn default_true() -> bool { true }
impl AppState {
    const fn new() -> Self {
        Self { v: 1, path: None, scaling: String::new(), pid: 0, kind: String::new(), auto_pause: true, autostart: false, fps: 30, quality: 2, pause_battery: false, pause_maximized: false, scale_mode: String::new() }
    }
    fn state_file() -> PathBuf {
        let root = std::env::var("APPDATA").unwrap_or_default();
        PathBuf::from(root).join("RustyWallpaper").join("state.json")
    }
    fn load() -> Option<Self> {
        let text = std::fs::read_to_string(Self::state_file()).ok()?;
        let mut value: Self = serde_json::from_str(&text).ok()?;
        if value.v != 1 {
            return None;
        }
        value.pid = std::process::id();
        Some(value)
    }
    fn save(&self) {
        if let Some(parent) = Self::state_file().parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string(self) {
            let _ = std::fs::write(Self::state_file(), text);
        }
    }
    fn clear_file() {
        let _ = std::fs::remove_file(Self::state_file());
    }
}

#[derive(Deserialize)]
struct Request {
    v: u32,
    cmd: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    scaling: Option<String>,
    #[serde(default)]
    fps_cap: Option<u32>,
    #[serde(default)]
    start_with_windows: Option<bool>,
    #[serde(default)]
    auto_pause: Option<bool>,
    #[serde(default)]
    quality: Option<u32>,
    #[serde(default)]
    pause_battery: Option<bool>,
    #[serde(default)]
    pause_maximized: Option<bool>,
    #[serde(default)]
    scale_mode: Option<String>,
}

#[derive(Serialize)]
struct ErrorBody {
    code: String,
    message: String,
}

#[derive(Serialize)]
struct Response {
    v: u32,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<AppState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<ErrorBody>,
}

struct IpcRequest {
    line: String,
    reply: Arc<(Mutex<Option<String>>, Condvar)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Scaling {
    Fill,
    Fit,
    Stretch,
    Center,
}
impl Scaling {
    fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "fill" => Some(Self::Fill),
            "fit" => Some(Self::Fit),
            "stretch" => Some(Self::Stretch),
            "center" => Some(Self::Center),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Fit => "fit",
            Self::Stretch => "stretch",
            Self::Center => "center",
        }
    }
}

struct Args {
    image: Option<PathBuf>,
    scaling: Scaling,
    verbose: bool,
    quit: bool,
    verify_seconds: Option<u64>,
    present_mode: PresentMode,
}

#[derive(Clone)]
struct Surface {
    hwnd: HWND,
    monitor: RECT,
}

#[derive(Clone, Copy)]
enum PresentMode {
    Once,
    Hz1,
    Hz30,
}

struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap: IDXGISwapChain1,
    upload: std::cell::RefCell<Option<ID3D11Texture2D>>,
}

struct EngineState {
    hidden: HWND,
    progman: HWND,
    defview: HWND,
    image: PathBuf,
    scaling: Scaling,
    surfaces: Vec<Surface>,
    gpu: Vec<Gpu>,
    present_mode: PresentMode,
    tray_added: bool,
}

thread_local! {
    static STATE: RefCell<Option<EngineState>> = const { RefCell::new(None) };
}

#[derive(Clone)]
struct ProcSample {
    pid: u32,
    name: String,
    ticks: u64,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn pwstr_text(ptr: PWSTR) -> String {
    if ptr.0.is_null() {
        return String::new();
    }
    let mut n = 0usize;
    unsafe {
        while *ptr.0.add(n) != 0 && n < 1024 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr.0, n))
    }
}

fn engine_log(event: &str) {
    let root = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let dir = PathBuf::from(root).join("RustyWallpaper");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("engine.log");
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() >= 256 * 1024 {
            let rotated = dir.join("engine.log.1");
            let _ = std::fs::remove_file(&rotated);
            let _ = std::fs::rename(&path, &rotated);
        }
    }
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let secs = millis / 1000;
    let ms = millis % 1000;
    let line = format!("{} {:03}Z {}\n", secs, ms, event);
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = file.write_all(line.as_bytes());
    }
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n as usize])
}

fn verbose_line(text: &str) {
    if VERBOSE.load(Ordering::Relaxed) {
        println!("VERBOSE {}", text);
    }
}

// ---------------- image decode and drawing ----------------

struct Decoded {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}

/// Remember the highest private working set (called every second by the watcher).
pub(crate) fn note_mem() {
    unsafe {
        let mut c = PROCESS_MEMORY_COUNTERS_EX2::default();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb);
        let kb = (c.PrivateWorkingSetSize / 1024) as u32;
        system::PEAK_PRIV_KB.fetch_max(kb, Ordering::Relaxed);
    }
}

static CPU_LAST: Mutex<Option<(Instant, u64)>> = Mutex::new(None);

fn diagnostics_json() -> String {
    use serde_json::json;
    note_mem();
    let (ws, private, peak_ws) = unsafe {
        let mut c = PROCESS_MEMORY_COUNTERS_EX2::default();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb);
        (
            c.PrivateWorkingSetSize as f64 / 1048576.0,
            c.PrivateUsage as f64 / 1048576.0,
            c.PeakWorkingSetSize as f64 / 1048576.0,
        )
    };
    let cpu = unsafe {
        let mut a = FILETIME::default();
        let mut b = FILETIME::default();
        let mut k = FILETIME::default();
        let mut u = FILETIME::default();
        let mut pct = 0.0f64;
        if GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).is_ok() {
            let ft = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
            let ticks = ft(k) + ft(u);
            let now = Instant::now();
            let mut last = CPU_LAST.lock().unwrap();
            if let Some((t0, n0)) = *last {
                let dt = now.duration_since(t0).as_secs_f64();
                if dt > 0.2 {
                    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
                    pct = (ticks.saturating_sub(n0) as f64 / 1e7) / dt / cores * 100.0;
                    *last = Some((now, ticks));
                } else {
                    pct = -1.0; // too soon, keep previous sample
                }
            } else {
                *last = Some((now, ticks));
            }
        }
        pct
    };
    let st = APP_STATE.lock().unwrap().clone();
    let paused = system::VIDEO_PAUSED.load(Ordering::Relaxed);
    let auto_pause = system::AUTO_PAUSE.load(Ordering::Relaxed);
    let (state, reason) = match st.kind.as_str() {
        "video" if paused => ("Paused", match system::PAUSE_REASON.load(Ordering::Relaxed) {
            2 => "The laptop is on battery, so decoding is stopped. The last frame stays on screen.",
            3 => "An app window is maximized, so decoding is stopped. The last frame stays on screen.",
            _ => "A fullscreen app is in front, so decoding is stopped. The last frame stays on screen.",
        }),
        "video" => ("Playing video", if auto_pause { "Will pause automatically when a fullscreen app opens." } else { "Auto-pause is off, so it keeps playing under fullscreen apps." }),
        "image" => ("Still image", "Nothing is decoding. A still image uses the least RAM."),
        _ => ("Idle", "No wallpaper is set."),
    };
    let name = st.path.as_deref().and_then(|p| std::path::Path::new(p).file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    json!({
        "v": 1, "ok": true,
        "diag": {
            "ram_mb": ws, "ram_peak_mb": system::PEAK_PRIV_KB.load(Ordering::Relaxed) as f64 / 1024.0,
            "private_bytes_mb": private, "peak_ws_mb": peak_ws, "cpu_pct": cpu,
            "state": state, "reason": reason, "paused": paused, "kind": st.kind, "file": name,
            "src_w": system::SRC_W.load(Ordering::Relaxed), "src_h": system::SRC_H.load(Ordering::Relaxed),
            "dec_w": system::DEC_W.load(Ordering::Relaxed), "dec_h": system::DEC_H.load(Ordering::Relaxed),
            "fps": system::FPS_X10.load(Ordering::Relaxed) as f64 / 10.0,
            "fps_cap": VIDEO_FPS.load(Ordering::Relaxed), "quality": SWAP_MODE.load(Ordering::Relaxed),
            "auto_pause": auto_pause,
        }
    })
    .to_string()
}

pub(crate) fn mem_line() -> String {
    unsafe {
        let mut c = PROCESS_MEMORY_COUNTERS_EX2::default();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        let _ = GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
            c.cb,
        );
        format!(
            "private_ws_mb={:.1} private_bytes_mb={:.1} peak_ws_mb={:.1}",
            c.PrivateWorkingSetSize as f64 / 1048576.0,
            c.PrivateUsage as f64 / 1048576.0,
            c.PeakWorkingSetSize as f64 / 1048576.0
        )
    }
}

/// Cheap validity check (header + first frame object, no pixel decode).
fn probe_image(path: &PathBuf) -> Result<(), String> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("CoCreateInstance(WIC) HRESULT=0x{:08X}", e.code().0))?;
        let p = wide(&path.to_string_lossy());
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR::from_raw(p.as_ptr()),
                None,
                windows::Win32::Foundation::GENERIC_READ,
                windows::Win32::Graphics::Imaging::WICDecodeMetadataCacheOnDemand,
            )
            .map_err(|e| format!("CreateDecoderFromFilename HRESULT=0x{:08X} path={}", e.code().0, path.display()))?;
        let frame = decoder.GetFrame(0).map_err(|e| format!("GetFrame(0) HRESULT=0x{:08X}", e.code().0))?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).map_err(|e| format!("GetSize HRESULT=0x{:08X}", e.code().0))?;
        if w == 0 || h == 0 {
            return Err("image has zero size".into());
        }
        Ok(())
    }
}

fn load_image(path: &PathBuf) -> Result<Decoded, String> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("CoCreateInstance(WIC) HRESULT=0x{:08X}", e.code().0))?;
        let p = wide(&path.to_string_lossy());
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR::from_raw(p.as_ptr()),
                None,
                windows::Win32::Foundation::GENERIC_READ,
                windows::Win32::Graphics::Imaging::WICDecodeMetadataCacheOnLoad,
            )
            .map_err(|e| {
                format!(
                    "CreateDecoderFromFilename HRESULT=0x{:08X} path={}",
                    e.code().0,
                    path.display()
                )
            })?;
        let frame = decoder
            .GetFrame(0)
            .map_err(|e| format!("GetFrame(0) HRESULT=0x{:08X}", e.code().0))?;
        let mut w = 0u32;
        let mut h = 0u32;
        frame
            .GetSize(&mut w, &mut h)
            .map_err(|e| format!("GetSize HRESULT=0x{:08X}", e.code().0))?;
        let converter = factory
            .CreateFormatConverter()
            .map_err(|e| format!("CreateFormatConverter HRESULT=0x{:08X}", e.code().0))?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppBGRA,
                windows::Win32::Graphics::Imaging::WICBitmapDitherTypeNone,
                None,
                0.0,
                windows::Win32::Graphics::Imaging::WICBitmapPaletteTypeCustom,
            )
            .map_err(|e| format!("Initialize(BGRA) HRESULT=0x{:08X}", e.code().0))?;
        let stride = w * 4;
        let mut bgra = vec![0u8; (stride * h) as usize];
        converter
            .CopyPixels(
                &WICRect {
                    X: 0,
                    Y: 0,
                    Width: w as i32,
                    Height: h as i32,
                },
                stride,
                &mut bgra,
            )
            .map_err(|e| format!("CopyPixels HRESULT=0x{:08X}", e.code().0))?;
        for px in bgra.chunks_exact_mut(4) {
            px[3] = 255;
        }
        Ok(Decoded {
            width: w,
            height: h,
            bgra,
        })
    }
}

fn dest_rect(scale: Scaling, mw: i32, mh: i32, iw: i32, ih: i32) -> (i32, i32, i32, i32) {
    match scale {
        Scaling::Stretch => (0, 0, mw, mh),
        Scaling::Center => ((mw - iw) / 2, (mh - ih) / 2, iw, ih),
        Scaling::Fill => {
            let s = (mw as f64 / iw as f64).max(mh as f64 / ih as f64);
            let dw = (iw as f64 * s).round() as i32;
            let dh = (ih as f64 * s).round() as i32;
            ((mw - dw) / 2, (mh - dh) / 2, dw, dh)
        }
        Scaling::Fit => {
            let s = (mw as f64 / iw as f64).min(mh as f64 / ih as f64);
            let dw = (iw as f64 * s).round() as i32;
            let dh = (ih as f64 * s).round() as i32;
            ((mw - dw) / 2, (mh - dh) / 2, dw, dh)
        }
    }
}

fn draw_surface(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    rect: RECT,
    img: &Decoded,
    scaling: Scaling,
) -> i32 {
    unsafe {
        let mw = rect.right - rect.left;
        let mh = rect.bottom - rect.top;
        let black: HBRUSH = std::mem::transmute(GetStockObject(BLACK_BRUSH));
        windows::Win32::Graphics::Gdi::FillRect(
            hdc,
            &RECT {
                left: 0,
                top: 0,
                right: mw,
                bottom: mh,
            },
            black,
        );
        SetStretchBltMode(hdc, HALFTONE);
        let (dx, dy, dw, dh) = dest_rect(
            scaling,
            mw,
            mh,
            img.width as i32,
            img.height as i32,
        );
        let mut bi = BITMAPINFOHEADER::default();
        bi.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.biWidth = img.width as i32;
        bi.biHeight = -(img.height as i32);
        bi.biPlanes = 1;
        bi.biBitCount = 32;
        bi.biCompression = 0;
        StretchDIBits(
            hdc,
            dx,
            dy,
            dw,
            dh,
            0,
            0,
            img.width as i32,
            img.height as i32,
            Some(img.bgra.as_ptr() as *const c_void),
            &bi as *const BITMAPINFOHEADER as *const BITMAPINFO,
            DIB_RGB_COLORS,
            SRCCOPY,
        )
    }
}

fn scaled_bgra(path: &PathBuf, scaling: Scaling, w: i32, h: i32) -> Result<Vec<u8>, String> {
    unsafe {
        let img = load_image(path)?;
        let mem_dc = CreateCompatibleDC(None);
        let mut bi = BITMAPINFO::default();
        let header = &mut bi.bmiHeader;
        header.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        header.biWidth = w;
        // Top-down DIB: row 0 in `bits` must be the TOP image row. A positive
        // height makes a bottom-up DIB and flips the upload to the texture.
        header.biHeight = -h;
        header.biPlanes = 1;
        header.biBitCount = 32;
        header.biCompression = 0;
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = match CreateDIBSection(Some(mem_dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) => b,
            Err(e) => {
                DeleteDC(mem_dc);
                return Err(format!("CreateDIBSection HRESULT=0x{:08X}", e.code().0));
            }
        };
        let old = SelectObject(mem_dc, HGDIOBJ(bitmap.0));
        draw_surface(
            mem_dc,
            RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            },
            &img,
            scaling,
        );
        drop(img); // free the full-resolution decode before allocating the copy
        let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
        std::ptr::copy_nonoverlapping(bits as *const u8, out.as_mut_ptr(), out.len());
        for px in out.chunks_exact_mut(4) {
            px[3] = 255;
        }
        SelectObject(mem_dc, old);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        DeleteDC(mem_dc);
        Ok(out)
    }
}

fn init_gpu(surface: &Surface, video: bool) -> Result<Gpu, String> {
    unsafe {
        let monitor_w = (surface.monitor.right - surface.monitor.left) as u32;
        let monitor_h = (surface.monitor.bottom - surface.monitor.top) as u32;
        let (w, h) = match SWAP_MODE.load(Ordering::Relaxed) {
            0 => (64u32, 64u32),
            1 => (monitor_w / 2, monitor_h / 2),
            3 => ((monitor_w / 4).max(320), (monitor_h / 4).max(180)),
            _ => (monitor_w, monitor_h),
        };
        let mut device = None;
        let mut context = None;
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT
            | if video { D3D11_CREATE_DEVICE_VIDEO_SUPPORT } else { Default::default() }
            | if MINPATH.load(Ordering::Relaxed) {
                D3D11_CREATE_DEVICE_SINGLETHREADED
            } else {
                Default::default()
            };
        let mut first_try = if WARP.load(Ordering::Relaxed) && !video {
            D3D_DRIVER_TYPE_WARP
        } else {
            D3D_DRIVER_TYPE_HARDWARE
        };
        let mut created = Err(windows::core::Error::empty());
        for _ in 0..2 {
            device = None;
            context = None;
            created = D3D11CreateDevice(
                None,
                first_try,
                HMODULE::default(),
                flags,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                7,
                Some(&mut device),
                None,
                Some(&mut context),
            );
            if created.is_ok() {
                break;
            }
            // No usable hardware GPU: fall back to the software driver.
            first_try = D3D_DRIVER_TYPE_WARP;
        }
        created.map_err(|e| format!("D3D11CreateDevice HRESULT=0x{:08X}", e.code().0))?;
        let device = device.unwrap();
        let context = context.unwrap();
        let factory: IDXGIFactory2 = CreateDXGIFactory1()
            .map_err(|e| format!("CreateDXGIFactory1 HRESULT=0x{:08X}", e.code().0))?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: Default::default(),
            Flags: 0,
        };
        let swap = factory
            .CreateSwapChainForHwnd(&device, surface.hwnd, &desc, None, None)
            .map_err(|e| format!("CreateSwapChainForHwnd HRESULT=0x{:08X}", e.code().0))?;
        vprintln!(
            "VERBOSE GPU hwnd={:?} {}x{} buffers=2 scaling=STRETCH effect=FLIP_DISCARD kept-alive",
            surface.hwnd, w, h
        );
        Ok(Gpu { device, context, swap, upload: std::cell::RefCell::new(None) })
    }
}

fn present_gpu(gpu: &Gpu, surface: &Surface, path: &PathBuf, scaling: Scaling) -> Result<(), String> {
    unsafe {
        let swap_desc = gpu
            .swap
            .GetDesc1()
            .map_err(|e| format!("GetDesc1 HRESULT=0x{:08X}", e.code().0))?;
        let w = swap_desc.Width as i32;
        let h = swap_desc.Height as i32;
        let bgra = scaled_bgra(path, scaling, w, h)?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        desc.Width = w as u32;
        desc.Height = h as u32;
        desc.MipLevels = 1;
        desc.ArraySize = 1;
        desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        desc.SampleDesc = DXGI_SAMPLE_DESC { Count: 1, Quality: 0 };
        desc.Usage = D3D11_USAGE_DEFAULT;
        let reuse = MINPATH.load(Ordering::Relaxed);
        let existing = gpu.upload.borrow().clone();
        let upload = if let Some(u) = existing {
            u
        } else {
            let mut upload_opt = None;
            gpu.device
                .CreateTexture2D(&desc, None, Some(&mut upload_opt))
                .map_err(|e| format!("CreateTexture2D HRESULT=0x{:08X}", e.code().0))?;
            let u = upload_opt.unwrap();
            if reuse {
                *gpu.upload.borrow_mut() = Some(u.clone());
            }
            u
        };
        let region = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: w as u32,
            bottom: h as u32,
            back: 1,
        };
        gpu.context.UpdateSubresource(
            &upload,
            0,
            Some(&region),
            bgra.as_ptr() as *const c_void,
            (w as usize * 4) as u32,
            0,
        );
        let backbuffer: ID3D11Texture2D = gpu
            .swap
            .GetBuffer(0)
            .map_err(|e| format!("GetBuffer HRESULT=0x{:08X}", e.code().0))?;
        gpu.context.CopyResource(&backbuffer, &upload);
        let pres = gpu.swap.Present(1, Default::default());
        if pres.is_err() {
            return Err(format!("Present HRESULT=0x{:08X}", pres.0));
        }
        drop(backbuffer);
        if !reuse {
            drop(upload);
        }
        Ok(())
    }
}

fn present_surface(surface: &Surface, path: &PathBuf, scaling: Scaling) -> Result<(), String> {
    if DRAW_PROGMAN_DC.load(Ordering::Relaxed) {
        let progman = STATE.with(|cell| cell.borrow().as_ref().map(|s| s.progman));
        if let Some(progman) = progman {
            let img = load_image(path)?;
            unsafe {
                let hdc = GetDC(Some(progman));
                let _ = draw_surface(hdc, surface.monitor, &img, scaling);
                ReleaseDC(Some(progman), hdc);
            }
            vprintln!("VERBOSE PROGMAN-DC drawn hwnd={:?}", progman);
        }
        return Ok(());
    }
    unsafe {
        let w = surface.monitor.right - surface.monitor.left;
        let h = surface.monitor.bottom - surface.monitor.top;
        let img = load_image(path)?;
        let mem_dc = CreateCompatibleDC(None);
        let mut bi = BITMAPINFO::default();
        let header = &mut bi.bmiHeader;
        header.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        header.biWidth = w;
        header.biHeight = -h;
        header.biPlanes = 1;
        header.biBitCount = 32;
        header.biCompression = 0;
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = match CreateDIBSection(Some(mem_dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) => b,
            Err(e) => {
                DeleteDC(mem_dc);
                return Err(format!("CreateDIBSection HRESULT=0x{:08X}", e.code().0));
            }
        };
        let old = SelectObject(mem_dc, HGDIOBJ(bitmap.0));
        let drawn = draw_surface(mem_dc, surface.monitor, &img, scaling);
        // StretchDIBits zeroes the destination alpha byte for 32bpp BI_RGB.
        // A layered window needs alpha 255 or DWM composites it as transparent.
        for px in std::slice::from_raw_parts_mut(bits as *mut u8, (w as usize) * (h as usize) * 4)
            .chunks_exact_mut(4)
        {
            px[3] = 255;
        }
        if VERBOSE.load(Ordering::Relaxed) {
            let mid = ((h as usize / 2) * (w as usize * 4)) + (w as usize / 2) * 4;
            let p = bits as *const u8;
            vprintln!(
                "VERBOSE DIB hwnd={:?} {}x{} StretchDIBits={} bits_null={} center_pixel={:08X} bgra={:02X}{:02X}{:02X}{:02X}",
                surface.hwnd, w, h, drawn, bits.is_null(), GetPixel(mem_dc, w / 2, h / 2).0,
                *p.add(mid), *p.add(mid + 1), *p.add(mid + 2), *p.add(mid + 3)
            );
        }
        drop(img);
        let screen_dc = GetDC(None);
        let pt = POINT { x: 0, y: 0 };
        let size = SIZE { cx: w as i32, cy: h as i32 };
        let mut blend = BLENDFUNCTION::default();
        blend.BlendOp = 0;
        blend.BlendFlags = 0;
        blend.SourceConstantAlpha = 255;
        blend.AlphaFormat = 0;
        let result = UpdateLayeredWindow(
            surface.hwnd,
            Some(screen_dc),
            Some(&pt),
            Some(&size),
            Some(mem_dc),
            Some(&pt),
            COLORREF(0),
            Some(&blend),
            ULW_OPAQUE,
        );
        ReleaseDC(None, screen_dc);
        SelectObject(mem_dc, old);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        DeleteDC(mem_dc);
        vprintln!("VERBOSE ULW hwnd={:?} result={:?} flags=OPAQUE alpha=255", surface.hwnd, result);
        result.map_err(|e| format!("UpdateLayeredWindow HRESULT=0x{:08X}", e.code().0))
    }
}

fn present_all() -> Result<(), String> {
    STATE.with(|cell| {
        let state = cell.borrow();
        let Some(state) = state.as_ref() else {
            return Ok(());
        };
        for (surface, gpu) in state.surfaces.iter().zip(state.gpu.iter()) {
            present_gpu(gpu, surface, &state.image, state.scaling)?;
        }
        Ok(())
    })
}

fn read_pixels(hdc: windows::Win32::Graphics::Gdi::HDC, w: i32, h: i32) -> [u32; 4] {
    let coords = [
        (w / 2, h / 2),
        (w / 4, h / 4),
        (w * 3 / 4, h * 3 / 4),
        (w / 2, h / 4),
    ];
    let mut out = [0u32; 4];
    for (i, (x, y)) in coords.iter().enumerate() {
        out[i] = unsafe { GetPixel(hdc, *x, *y) }.0;
    }
    out
}

fn paint_surface(hwnd: HWND) {
    let count = PAINT_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    if VERBOSE.load(Ordering::Relaxed) {
        unsafe {
            let mut r = RECT::default();
            let clip = GetClipBox(hdc, &mut r);
            let mut ur = RECT::default();
            let upd = GetUpdateRect(hwnd, Some(&mut ur), false);
            let mut wr = RECT::default();
            GetWindowRect(hwnd, &mut wr);
            vprintln!(
                "VERBOSE PAINT n={} hwnd={:?} visible={} iconic={} window=({},{},{},{}) paint=({},{},{},{}) clip_type={} clip=({},{},{},{}) update={} update_rect=({},{},{},{})",
                count, hwnd, IsWindowVisible(hwnd).as_bool(), IsIconic(hwnd).as_bool(),
                wr.left, wr.top, wr.right, wr.bottom,
                ps.rcPaint.left, ps.rcPaint.top, ps.rcPaint.right, ps.rcPaint.bottom,
                clip.0, r.left, r.top, r.right, r.bottom, upd.as_bool(),
                ur.left, ur.top, ur.right, ur.bottom
            );
            // Win32 has no DCX_NOCLIP* constants; omitting CLIPCHILDREN/CLIPSIBLINGS
            // is the "no clip siblings/children" case. Raw flags below.
            for (label, flags) in [
                ("DCX_CACHE", 0x0002u32),
                ("DCX_CACHE|NOCLIP", 0x0002u32),
                ("DCX_CACHE|PARENTCLIP", 0x0022u32),
                ("DCX_CACHE|CLIPSIBLINGS", 0x0012u32),
                ("DCX_CACHE|CLIPCHILDREN", 0x000Au32),
            ] {
                let dc = GetDCEx(Some(hwnd), None, GET_DCX_FLAGS(flags));
                if !dc.is_invalid() {
                    let mut cr = RECT::default();
                    let ct = GetClipBox(dc, &mut cr);
                    vprintln!(
                        "VERBOSE DCX hwnd={:?} {} flags=0x{:04X} clip_type={} clip=({},{},{},{})",
                        hwnd, label, flags, ct.0, cr.left, cr.top, cr.right, cr.bottom
                    );
                    ReleaseDC(Some(hwnd), dc);
                }
            }
        }
    }
    vprintln!("VERBOSE PAINT-NO-DRAW hwnd={:?} n={} layered content comes from UpdateLayeredWindow", hwnd, count);
    unsafe {
        ValidateRect(Some(hwnd), None);
        EndPaint(hwnd, &ps);
    }
}

// ---------------- Progman hierarchy and surfaces ----------------

fn discover_hierarchy(verbose: bool) -> Result<(HWND, HWND, bool), (String, u32)> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), None).map_err(|e| {
            (
                "step=FindWindowW(Progman)".to_string(),
                e.code().0 as u32,
            )
        })?;
        let mut result = 0usize;
        let timeout = SendMessageTimeoutW(
            progman,
            0x052C,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            1000,
            Some(&mut result),
        );
        if verbose {
            println!(
                "VERBOSE SendMessageTimeout(Progman,0x052C) ok={:?} result={}",
                timeout, result
            );
        }
        if let Ok(v) = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None) {
            return Ok((progman, v, true));
        }
        // Top-level WorkerW layout.
        let mut found: Option<(HWND, HWND)> = None;
        enum_top_level(|hwnd| {
            if class_name(hwnd) == "WorkerW" {
                if let Ok(v) = FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), None) {
                    found = Some((hwnd, v));
                }
            }
            true
        });
        if let Some((_workerw, defview)) = found {
            return Ok((progman, defview, false));
        }
        Err((
            "step=FindWindowExW(SHELLDLL_DefView under Progman and top-level WorkerW)"
                .to_string(),
            windows::Win32::Foundation::GetLastError().0 as u32,
        ))
    }
}

unsafe fn enum_top_level<F: FnMut(HWND) -> bool>(mut f: F) {
    unsafe extern "system" fn thunk(
        hwnd: HWND,
        lparam: LPARAM,
    ) -> windows::core::BOOL {
        let f = &mut *(lparam.0 as *mut &mut dyn FnMut(HWND) -> bool);
        windows::core::BOOL(if f(hwnd) { 1 } else { 0 })
    }
    let mut closure: &mut dyn FnMut(HWND) -> bool = &mut f;
    let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(
        Some(thunk),
        LPARAM(&mut closure as *mut _ as isize),
    );
}

unsafe extern "system" fn enum_monitors_callback(
    monitor: windows::Win32::Graphics::Gdi::HMONITOR,
    _hdc: windows::Win32::Graphics::Gdi::HDC,
    _clip: *mut RECT,
    data: LPARAM,
) -> windows::core::BOOL {
    let list = &mut *(data.0 as *mut Vec<RECT>);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    GetMonitorInfoW(monitor, &mut mi);
    list.push(mi.rcMonitor);
    windows::core::BOOL(1)
}

fn monitor_rects() -> Vec<RECT> {
    let mut list: Vec<RECT> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(enum_monitors_callback),
            LPARAM(&mut list as *mut _ as isize),
        );
    }
    list
}

fn log_progman_children(progman: HWND) {
    unsafe {
        let mut child: HWND = GetWindow(progman, GW_CHILD).unwrap_or_default();
        let mut n = 0;
        loop {
            let h = child;
            if h.0.is_null() {
                break;
            }
            let cls = class_name(h);
            if cls != "SHELLDLL_DefView" && cls != "WorkerW" && cls != "RustyEngineSurface" {
                vprintln!("VERBOSE OTHER-WALLAPP z={} hwnd={:?} class={}", n, h, cls);
            } else {
                vprintln!("VERBOSE PROGMAN-CHILD z={} hwnd={:?} class={}", n, h, cls);
            }
            child = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
            n += 1;
            if n > 64 {
                break;
            }
        }
    }
}

fn create_surfaces(state: &mut EngineState) -> Result<(), String> {
    unsafe {
        let monitors = monitor_rects();
        if monitors.is_empty() {
            return Err("EnumDisplayMonitors returned no monitors".to_string());
        }
        let mut surfaces = Vec::new();
        for rect in monitors {
            let x = rect.left;
            let y = rect.top;
            let w = rect.right - rect.left;
            let h = rect.bottom - rect.top;
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | if NO_LAYERED.load(Ordering::Relaxed) {
                        Default::default()
                    } else {
                        WS_EX_LAYERED
                    }
                    | if NO_TRANSPARENT.load(Ordering::Relaxed) {
                        Default::default()
                    } else {
                        WS_EX_TRANSPARENT
                    },
                SURFACE_CLASS,
                None,
                WS_POPUP | WS_VISIBLE,
                x,
                y,
                w,
                h,
                None,
                None,
                None,
                None,
            )
            .map_err(|e| format!("CreateWindowExW surface HRESULT=0x{:08X}", e.code().0))?;
            if !NO_LAYERED.load(Ordering::Relaxed) {
                SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)
                    .map_err(|e| format!("SetLayeredWindowAttributes HRESULT=0x{:08X}", e.code().0))?;
            }
            if TOP_AFTER_DEFVIEW.load(Ordering::Relaxed) {
                SetWindowPos(
                    hwnd,
                    Some(state.defview),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                )
                .map_err(|e| format!("SetWindowPos(top-after-defview) HRESULT=0x{:08X}", e.code().0))?;
            } else if DEFVIEW_PARENT.load(Ordering::Relaxed) {
                SetParent(hwnd, Some(state.defview))
                    .map_err(|e| format!("SetParent(defview) HRESULT=0x{:08X}", e.code().0))?;
                SetWindowPos(
                    hwnd,
                    Some(HWND_BOTTOM),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                )
                .map_err(|e| format!("SetWindowPos(defview-bottom) HRESULT=0x{:08X}", e.code().0))?;
            } else if TOP_BEHIND.load(Ordering::Relaxed) {
                SetWindowPos(
                    hwnd,
                    Some(state.progman),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                )
                .map_err(|e| format!("SetWindowPos(top-behind) HRESULT=0x{:08X}", e.code().0))?;
            } else if !NO_PARENT.load(Ordering::Relaxed) {
                let parent = if WORKERW_PARENT.load(Ordering::Relaxed) {
                    FindWindowExW(Some(state.progman), None, w!("WorkerW"), None)
                        .unwrap_or(state.progman)
                } else {
                    state.progman
                };
                SetParent(hwnd, Some(parent))
                    .map_err(|e| format!("SetParent HRESULT=0x{:08X}", e.code().0))?;
                let insert_after = if ABOVE_DEFVIEW.load(Ordering::Relaxed) {
                    HWND_TOP
                } else {
                    state.defview
                };
                SetWindowPos(
                    hwnd,
                    Some(insert_after),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                )
                .map_err(|e| format!("SetWindowPos HRESULT=0x{:08X}", e.code().0))?;
            }
            ShowWindow(hwnd, SW_SHOW);
            let mut wr = RECT::default();
            GetWindowRect(hwnd, &mut wr);
            let actual = (wr.left, wr.top, wr.right, wr.bottom);
            let expected = (rect.left, rect.top, rect.right, rect.bottom);
            let ancestor = GetAncestor(hwnd, GA_PARENT);
            vprintln!(
                "VERBOSE SURFACE hwnd={:?} parent={:?} parent_is_progman={} getparent={:?} progman={:?} exstyle={:08X} rect=({},{},{},{}) monitor=({},{},{},{})",
                hwnd,
                ancestor,
                ancestor == state.progman,
                GetParent(hwnd).ok(),
                state.progman.0,
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
                actual.0,
                actual.1,
                actual.2,
                actual.3,
                expected.0,
                expected.1,
                expected.2,
                expected.3
            );
            surfaces.push(Surface { hwnd, monitor: rect });
        }
        state.surfaces = surfaces;
        log_progman_children(state.progman);
        Ok(())
    }
}

fn destroy_surfaces() {
    video::stop_all();
    STATE.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut() {
            state.gpu.clear();
            for surface in state.surfaces.drain(..) {
                unsafe {
                    let _ = DestroyWindow(surface.hwnd);
                }
            }
        }
    });
}

// ---------------- tray icon ----------------

fn add_tray(hidden: HWND) {
    unsafe {
        let mut data = NOTIFYICONDATAW::default();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hidden;
        data.uID = TRAY_ID;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = WM_APP_TRAY;
        // Icon 1 is the Rusty Wallpaper icon embedded by build.rs; fall back to the stock one.
        data.hIcon = GetModuleHandleW(None)
            .ok()
            .and_then(|h| LoadIconW(Some(h.into()), PCWSTR(1 as *const u16)).ok())
            .unwrap_or_else(|| LoadIconW(None, IDI_APPLICATION).unwrap_or_default());
        let tip = wide("Rusty Wallpaper");
        let n = tip.len().min(data.szTip.len());
        data.szTip[..n].copy_from_slice(&tip[..n]);
        let ok = Shell_NotifyIconW(NIM_ADD, &data);
        vprintln!("VERBOSE Shell_NotifyIconW(NIM_ADD)={}", ok.as_bool() as u32);
    }
}

fn remove_tray() {
    unsafe {
        let mut data = NOTIFYICONDATAW::default();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = STATE.with(|c| c.borrow().as_ref().map(|s| s.hidden).unwrap_or_default());
        data.uID = TRAY_ID;
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

fn open_gui() {
    unsafe {
        // The engine and the GUI are the same exe now. The GUI is the other running copy.
        let exe = std::env::current_exe().unwrap_or_default();
        let my_pid = std::process::id();
        let exe_name = exe.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let existing = process_snapshot()
            .into_iter()
            .find(|p| p.pid != my_pid && p.name.eq_ignore_ascii_case(&exe_name))
            .map(|p| p.pid);
        let mut focused = false;
        if let Some(pid) = existing {
            unsafe extern "system" fn focus_cb(
                hwnd: HWND,
                lparam: LPARAM,
            ) -> windows::core::BOOL {
                let target = lparam.0 as u32;
                let mut owner = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut owner));
                if owner == target && IsWindowVisible(hwnd).as_bool() {
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                    GUI_FOCUSED.store(true, Ordering::Relaxed);
                    return windows::core::BOOL(0);
                }
                windows::core::BOOL(1)
            }
            GUI_FOCUSED.store(false, Ordering::Relaxed);
            let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(
                Some(focus_cb),
                LPARAM(pid as isize),
            );
            focused = GUI_FOCUSED.load(Ordering::Relaxed);
        }
        if focused {
            engine_log("tray Open: focused existing GUI window");
            return;
        }
        if !exe.is_file() {
            engine_log("tray Open failed: gui executable not found next to engine");
            return;
        }
        let working_dir = exe.parent().unwrap_or_else(|| std::path::Path::new("."));
        match std::process::Command::new(&exe)
            .current_dir(working_dir)
            .spawn()
        {
            Ok(child) => engine_log(&format!("tray Open: launched GUI pid={}", child.id())),
            Err(e) => engine_log(&format!("tray Open failed: CreateProcess error={} GetLastError={}", e, get_last_error())),
        }
    }
}

fn show_tray_menu(hidden: HWND) {
    unsafe {
        let menu = match CreatePopupMenu() {
            Ok(m) => m,
            Err(_) => return,
        };
        AppendMenuW(menu, MF_STRING, 2, w!("Open Rusty Wallpaper"));
        AppendMenuW(menu, MF_STRING, 3, w!("Clear wallpaper"));
        // Start-with-Windows and pause-on-fullscreen live in the GUI Settings page.
        AppendMenuW(menu, MF_STRING, 1, w!("Quit"));
        let _ = SetMenuDefaultItem(menu, 2, 0); // Open Rusty Wallpaper is default (bold)
        let mut pt = POINT::default();
        GetCursorPos(&mut pt);
        SetForegroundWindow(hidden);
        let cmd = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_RETURNCMD,
            pt.x,
            pt.y,
            Some(0),
            hidden,
            None,
        );
        // TrackPopupMenu with TPM_RETURNCMD does NOT generate WM_COMMAND.
        // It returns the selected id; repost it to the hidden window so all
        // three items take the same WM_COMMAND path.
        PostMessageW(Some(hidden), WM_NULL, WPARAM(0), LPARAM(0));
        if cmd.0 != 0 {
            PostMessageW(
                Some(hidden),
                WM_COMMAND,
                WPARAM(cmd.0 as usize),
                LPARAM(0),
            );
        }
    }
}

// ---------------- window procedures ----------------

unsafe extern "system" fn hidden_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_APP_IPC {
        handle_ipc_requests();
        return LRESULT(0);
    }
    if msg == WM_APP_QUIT || msg == WM_CLOSE {
        PostQuitMessage(0);
        return LRESULT(0);
    }
    if msg == WM_COMMAND {
        match wparam.0 as u32 & 0xffff {
            1 => {
                engine_log("tray command Quit received");
                PostQuitMessage(0);
                return LRESULT(0);
            }
            2 => {
                engine_log("tray command Open Rusty Wallpaper received");
                open_gui();
                return LRESULT(0);
            }
            4 => {
                let _ = system::set_autostart(!system::autostart_enabled());
                return LRESULT(0);
            }
            5 => {
                let on = !system::AUTO_PAUSE.load(Ordering::Relaxed);
                system::AUTO_PAUSE.store(on, Ordering::Relaxed);
                let mut st = APP_STATE.lock().unwrap();
                st.auto_pause = on;
                st.save();
                engine_log(&format!("auto-pause -> {}", on));
                return LRESULT(0);
            }
            3 => {
                engine_log("tray command Clear wallpaper received");
                clear_image();
                return LRESULT(0);
            }
            _ => {}
        }
    }
    if msg == WM_APP_TRAY && wparam.0 as u32 == TRAY_ID {
        match lparam.0 as u32 {
            WM_RBUTTONUP => {
                show_tray_menu(hwnd);
                return LRESULT(0);
            }
            WM_LBUTTONDBLCLK => {
                engine_log("tray double-click: Open");
                open_gui();
                return LRESULT(0);
            }
            // WM_LBUTTONUP alone deliberately does nothing.
            _ => {}
        }
    }
    if msg == TASKBAR_CREATED.load(Ordering::Relaxed) && TASKBAR_CREATED.load(Ordering::Relaxed) != 0
    {
        vprintln!("VERBOSE TaskbarCreated: re-adding tray icon and re-presenting surfaces");
        add_tray(hwnd);
        if let Err(e) = present_all() {
            eprintln!("engine: TaskbarCreated re-present failed: {}", e);
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn surface_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_PAINT {
        paint_surface(hwnd);
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn register_classes() -> Result<(), String> {
    unsafe {
        let hidden = WNDCLASSW {
            lpfnWndProc: Some(hidden_wnd_proc),
            lpszClassName: HIDDEN_CLASS,
            ..Default::default()
        };
        if RegisterClassW(&hidden) == 0 {
            return Err(format!("RegisterClassW(hidden) GetLastError={}", get_last_error()));
        }
        let surface = WNDCLASSW {
            style: windows::Win32::UI::WindowsAndMessaging::CS_HREDRAW
                | windows::Win32::UI::WindowsAndMessaging::CS_VREDRAW,
            lpfnWndProc: Some(surface_wnd_proc),
            lpszClassName: SURFACE_CLASS,
            ..Default::default()
        };
        if RegisterClassW(&surface) == 0 {
            return Err(format!("RegisterClassW(surface) GetLastError={}", get_last_error()));
        }
        Ok(())
    }
}

// ---------------- measurement ----------------

unsafe fn get_last_error() -> u32 {
    windows::Win32::Foundation::GetLastError().0 as u32
}

unsafe fn process_snapshot() -> Vec<ProcSample> {
    let snap = CreateToolhelp32Snapshot(2, 0);
    if snap.is_null() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut e: ProcessEntry32W = std::mem::zeroed();
    e.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
    let mut ok = Process32FirstW(snap, &mut e);
    while ok != 0 {
        let end = e.sz_exe_file.iter().position(|&c| c == 0).unwrap_or(260);
        let name = String::from_utf16_lossy(&e.sz_exe_file[..end]);
        let h = windows::Win32::System::Threading::OpenProcess(
            windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            e.th32_process_id,
        );
        if let Ok(h) = h {
            let mut a = FILETIME::default();
            let mut b = FILETIME::default();
            let mut k = FILETIME::default();
            let mut u = FILETIME::default();
            if GetProcessTimes(h, &mut a, &mut b, &mut k, &mut u).is_ok() {
                out.push(ProcSample {
                    pid: e.th32_process_id,
                    name,
                    ticks: ft(k) + ft(u),
                });
            }
        }
        ok = Process32NextW(snap, &mut e);
    }
    CloseHandle(snap);
    out
}

unsafe fn thread_ticks() -> std::collections::HashMap<u32, u64> {
    let snap = CreateToolhelp32Snapshot(4, 0);
    let mut map = std::collections::HashMap::new();
    if snap.is_null() {
        return map;
    }
    let mut e = ThreadEntry32 {
        dw_size: std::mem::size_of::<ThreadEntry32>() as u32,
        ..Default::default()
    };
    let mut ok = Thread32First(snap, &mut e);
    while ok != 0 {
        if e.th32_owner_process_id == std::process::id() {
            if let Ok(h) = OpenThread(
                windows::Win32::System::Threading::THREAD_QUERY_INFORMATION,
                false,
                e.th32_thread_id,
            ) {
                let mut a = FILETIME::default();
                let mut b = FILETIME::default();
                let mut k = FILETIME::default();
                let mut u = FILETIME::default();
                if GetThreadTimes(h, &mut a, &mut b, &mut k, &mut u).is_ok() {
                    map.insert(e.th32_thread_id, ft(k) + ft(u));
                }
            }
        }
        ok = Thread32Next(snap, &mut e);
    }
    CloseHandle(snap);
    map
}

unsafe fn ft(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

unsafe fn cpu_ticks() -> u64 {
    let mut a = FILETIME::default();
    let mut b = FILETIME::default();
    let mut k = FILETIME::default();
    let mut u = FILETIME::default();
    if GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).is_ok() {
        ft(k) + ft(u)
    } else {
        0
    }
}

struct PdhSession {
    query: *mut c_void,
    counters: Vec<*mut c_void>,
}
impl PdhSession {
    fn new(paths: &[&str]) -> Self {
        unsafe {
            let mut query = std::ptr::null_mut();
            let mut counters = Vec::new();
            if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 {
                return Self {
                    query: std::ptr::null_mut(),
                    counters,
                };
            }
            for p in paths {
                let w = wide(p);
                let mut c = std::ptr::null_mut();
                if PdhAddEnglishCounterW(query, w.as_ptr(), 0, &mut c) == 0 {
                    counters.push(c);
                }
            }
            Self { query, counters }
        }
    }
    fn collect(&self) {
        if !self.query.is_null() {
            unsafe {
                PdhCollectQueryData(self.query);
            }
        }
    }
    fn values(&self, index: usize) -> Vec<(String, f64)> {
        unsafe {
            if index >= self.counters.len() {
                return Vec::new();
            }
            let c = self.counters[index];
            let mut size = 0u32;
            let mut count = 0u32;
            let probe = PdhGetFormattedCounterArrayW(
                c,
                512,
                &mut size,
                &mut count,
                std::ptr::null_mut(),
            );
            if probe != 0 && probe != 0x80000705u32 as i32 && probe != 0x800007D2u32 as i32 {
                return Vec::new();
            }
            let cap = (size as usize / std::mem::size_of::<PdhFmtCounterValueItemW>()).max(4096);
            let mut items = vec![PdhFmtCounterValueItemW::default(); cap];
            let mut size2 = (cap * std::mem::size_of::<PdhFmtCounterValueItemW>()) as u32;
            let mut count2 = 0u32;
            let rc = PdhGetFormattedCounterArrayW(c, 512, &mut size2, &mut count2, items.as_mut_ptr());
            let mut out = Vec::new();
            if rc == 0 {
                for item in items.iter().take(count2 as usize) {
                    out.push((pwstr_text(item.sz_name), item.fmt_value.value.double_value));
                }
            }
            out
        }
    }
}
impl Drop for PdhSession {
    fn drop(&mut self) {
        if !self.query.is_null() {
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}

fn verify_thread(seconds: u64, hidden_ptr: usize) {
    std::thread::spawn(move || {
        let hidden = HWND(hidden_ptr as *mut c_void);
        let start = Instant::now();
        let window_start = Instant::now() + Duration::from_secs(5);
        let sample_at = start + Duration::from_secs(seconds);
        unsafe {
            let pdh = PdhSession::new(&[
                r"\Processor Information(_Total)\% Processor Time",
                r"\Processor Information(_Total)\% Processor Performance",
                r"\GPU Engine(*)\Utilization Percentage",
                r"\GPU Process Memory(*)\Dedicated Usage",
                r"\Process(rusty_wallpaper*)\Working Set - Private",
            ]);
            while Instant::now() < window_start {
                std::thread::sleep(Duration::from_millis(20));
            }
            pdh.collect();
            let t0 = Instant::now();
            let c0 = cpu_ticks();
            let threads0 = thread_ticks();
            while Instant::now() < t0 + Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(20));
            }
            pdh.collect();
            let wall = t0.elapsed().as_secs_f64().max(0.001);
            let process_cpu = (cpu_ticks().saturating_sub(c0)) as f64 / 10_000_000.0;

            let sys_cpu = pdh.values(0).first().map(|v| v.1).unwrap_or(0.0);
            let clock = pdh.values(1).first().map(|v| v.1).unwrap_or(0.0);
            let proc_ws_pdh: f64 = pdh.values(4).iter().map(|v| v.1).sum();
            let needle = format!("pid_{}_", std::process::id());
            let mut our3d = 0.0;
            let mut sys3d = 0.0;
            let mut ded = 0.0;
            for (name, value) in pdh.values(2) {
                let lower = name.to_lowercase();
                if lower.contains("engtype_3d") {
                    sys3d += value;
                    if lower.contains(&needle) {
                        our3d += value;
                    }
                }
            }
            for (name, value) in pdh.values(3) {
                if name.to_lowercase().contains(&needle) {
                    ded += value;
                }
            }
            let threads1 = thread_ticks();
            let mut rows: Vec<(u32, f64)> = Vec::new();
            for (tid, t1) in threads1 {
                let before = threads0.get(&tid).copied().unwrap_or(t1);
                rows.push((tid, (t1.saturating_sub(before)) as f64 / 10_000_000.0));
            }
            rows.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            let thread_total: f64 = rows.iter().map(|(_, s)| *s).sum();
            let cpu_seconds = if process_cpu > 0.0 { process_cpu } else { thread_total };
            let cores = std::thread::available_parallelism()
                .map(|n| n.get() as f64)
                .unwrap_or(1.0);
            let core_pct = cpu_seconds / wall * 100.0;
            let total_pct = core_pct / cores;
            for (tid, secs) in rows.iter().take(8) {
                let role = if *tid == MAIN_TID.load(Ordering::Relaxed) {
                    "main message loop"
                } else {
                    "worker"
                };
                println!(
                    "THREAD tid={} role={} cpu_seconds={:.3} one_core_pct={:.2}",
                    tid,
                    role,
                    secs,
                    secs / wall * 100.0
                );
            }
            let mut others: Vec<(String, u32, f64)> = Vec::new();
            let before = START_PROCS.lock().unwrap().clone();
            if !before.is_empty() {
                for p in process_snapshot() {
                    if p.pid == std::process::id() {
                        continue;
                    }
                    if let Some(b) = before.iter().find(|x| x.pid == p.pid) {
                        let s = (p.ticks.saturating_sub(b.ticks)) as f64 / 10_000_000.0;
                        others.push((p.name, p.pid, s / wall * 100.0 / cores));
                    }
                }
                others.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
                others.truncate(3);
                println!(
                    "BGPROCS {}",
                    others
                        .iter()
                        .map(|(n, p, c)| format!("{}({}):{:.2}%", n, p, c))
                        .collect::<Vec<_>>()
                        .join(" ")
                );
            }
            let top = others.first().map(|v| v.2).unwrap_or(0.0);
            let bg_cpu = (sys_cpu - total_pct).max(0.0);
            let bg_gpu = (sys3d - our3d).max(0.0);
            let noisy = bg_cpu > 10.0 || top > 5.0 || bg_gpu > 10.0;

            if seconds >= 60 {
                for t in [10u64, 30, 58] {
                    while Instant::now() < start + Duration::from_secs(t) {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    pdh.collect();
                    let pdh_ws_mb: f64 = pdh.values(4).iter().map(|v| v.1).sum::<f64>() / 1048576.0;
                    let mut c = PROCESS_MEMORY_COUNTERS_EX2::default();
                    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
                    let _ = GetProcessMemoryInfo(
                        GetCurrentProcess(),
                        &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
                        c.cb,
                    );
                    println!(
                        "WATCH t={} private_ws_mb={:.2} ws_mb={:.2} private_bytes_mb={:.2} pdh_proc_ws_mb={:.2}",
                        t,
                        c.PrivateWorkingSetSize as f64 / 1048576.0,
                        c.WorkingSetSize as f64 / 1048576.0,
                        c.PrivateUsage as f64 / 1048576.0,
                        pdh_ws_mb
                    );
                }
            }
            while Instant::now() < sample_at {
                std::thread::sleep(Duration::from_millis(20));
            }
            let mut counters = PROCESS_MEMORY_COUNTERS_EX2::default();
            counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
            let _ = GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut counters as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
                counters.cb,
            );
            let mut handles = 0u32;
            GetProcessHandleCount(GetCurrentProcess(), &mut handles);
            let mut modules = [windows::Win32::Foundation::HMODULE::default(); 512];
            let mut needed = 0u32;
            EnumProcessModules(
                GetCurrentProcess(),
                modules.as_mut_ptr(),
                (modules.len() * std::mem::size_of::<windows::Win32::Foundation::HMODULE>()) as u32,
                &mut needed,
            );
            let dlls = needed as usize / std::mem::size_of::<windows::Win32::Foundation::HMODULE>();
            println!(
                "MEASURE private_ws_mb={:.2} ws_mb={:.2} private_bytes_mb={:.2} proc_ws_pdh_mb={:.2} handles={} dlls={} cpu_seconds={:.3} cpu_one_core_pct={:.2} cpu_total_pct={:.2} sys_cpu_pct={:.2} bg_cpu_pct={:.2} gpu3d={:.2} sys_gpu3d={:.2} bg_gpu3d={:.2} gpu_ded_mb={:.2} clock_pct={:.0} noisy={}",
                counters.PrivateWorkingSetSize as f64 / 1048576.0,
                counters.WorkingSetSize as f64 / 1048576.0,
                counters.PrivateUsage as f64 / 1048576.0,
                proc_ws_pdh / 1048576.0,
                handles,
                dlls,
                cpu_seconds,
                core_pct,
                total_pct,
                sys_cpu,
                bg_cpu,
                our3d,
                sys3d,
                bg_gpu,
                ded / 1048576.0,
                clock,
                noisy as u32
            );
        }
        unsafe {
            let _ = PostMessageW(Some(hidden), WM_APP_QUIT, WPARAM(0), LPARAM(0));
        }
    });
}

// ---------------- IPC ----------------

fn current_user_sddl() -> String {
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess().0, 8, &mut token) == 0 {
            return "D:P(A;;GA;;;SY)".to_string();
        }
        let mut buffer = [0u8; 1024];
        let mut returned = 0u32;
        let ok = GetTokenInformation(
            token,
            1,
            buffer.as_mut_ptr() as *mut c_void,
            buffer.len() as u32,
            &mut returned,
        );
        let mut sid_string = "SY".to_string();
        if ok != 0 {
            let user = &*(buffer.as_ptr() as *const TokenUser);
            let mut p = PWSTR::null();
            if ConvertSidToStringSidW(user.user.sid, &mut p) != 0 {
                sid_string = pwstr_text(p);
                LocalFree(p.0 as *mut c_void);
            }
        }
        CloseHandle(token);
        format!("D:P(A;;GA;;;{})", sid_string)
    }
}

fn pipe_name() -> String {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".to_string());
    format!(r"\\.\pipe\RustyWallpaper-{}", user)
}

fn ok_response() -> String {
    serde_json::to_string(&Response {
        v: 1,
        ok: true,
        state: Some({
            let mut s = APP_STATE.lock().unwrap().clone();
            s.autostart = system::autostart_enabled(); // live value from the registry
            s.auto_pause = system::AUTO_PAUSE.load(Ordering::Relaxed);
            s.fps = VIDEO_FPS.load(Ordering::Relaxed);
            s.quality = SWAP_MODE.load(Ordering::Relaxed);
            s.pause_battery = system::PAUSE_BATTERY.load(Ordering::Relaxed);
            s.pause_maximized = system::PAUSE_MAXIMIZED.load(Ordering::Relaxed);
            if Scaling::parse(&s.scale_mode).is_none() { s.scale_mode = "fill".to_string(); }
            s
        }),
        error: None,
    })
    .unwrap_or_else(|_| r#"{"v":1,"ok":false}"#.to_string())
}

fn err_response(code: &str, message: &str) -> String {
    serde_json::to_string(&Response {
        v: 1,
        ok: false,
        state: Some(APP_STATE.lock().unwrap().clone()),
        error: Some(ErrorBody { code: code.to_string(), message: message.to_string() }),
    })
    .unwrap_or_else(|_| r#"{"v":1,"ok":false}"#.to_string())
}

fn destroy_wall() {
    destroy_surfaces();
    STATE.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut() {
            state.progman = HWND::default();
            state.defview = HWND::default();
        }
    });
}

fn apply_image(path_text: &str, scaling_text: &str) -> Result<(), (String, String)> {
    let path = PathBuf::from(path_text);
    if !path.is_absolute() {
        return Err(("unsupported".into(), "path must be absolute".into()));
    }
    if !path.exists() {
        return Err(("file_missing".into(), format!("file not found: {}", path.display())));
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let is_video = video::is_video_ext(&ext);
    if !is_video && !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
        return Err((
            "unsupported".into(),
            format!("unsupported extension: {} (GIF is not supported, convert it to mp4)", ext),
        ));
    }
    let scaling = Scaling::parse(scaling_text).unwrap_or(Scaling::Fill);
    if !is_video {
        // Header-only check: the full decode happens once, in present_all.
        if let Err(e) = probe_image(&path) {
            return Err(("decode_failed".into(), e));
        }
    }
    let hierarchy = match discover_hierarchy(false) {
        Ok(v) => v,
        Err((step, code)) => {
            return Err(("no_desktop".into(), format!("{} GetLastError={}", step, code)))
        }
    };
    destroy_wall();
    STATE.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut() {
            state.progman = hierarchy.0;
            state.defview = hierarchy.1;
            state.image = path.clone();
            state.scaling = scaling;
        }
    });
    let created = STATE.with(|cell| {
        let mut borrowed = cell.borrow_mut();
        create_surfaces(borrowed.as_mut().unwrap())
    });
    if let Err(e) = created {
        destroy_wall();
        return Err(("no_desktop".into(), e));
    }
    let gpus = STATE.with(|cell| {
        let mut borrowed = cell.borrow_mut();
        let state = borrowed.as_mut().unwrap();
        let mut result = Ok(());
        for surface in &state.surfaces {
            match init_gpu(surface, is_video) {
                Ok(gpu) => state.gpu.push(gpu),
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        result
    });
    if let Err(e) = gpus {
        destroy_wall();
        return Err(("no_desktop".into(), e));
    }
    if is_video {
        let fps = VIDEO_FPS.load(Ordering::Relaxed);
        let started = STATE.with(|cell| {
            let borrowed = cell.borrow();
            let state = borrowed.as_ref().unwrap();
            let mut result = Ok(());
            for gpu in &state.gpu {
                if let Err(e) = video::start(gpu, &path, scaling, fps) {
                    result = Err(e);
                    break;
                }
            }
            result
        });
        if let Err(e) = started {
            // Keep the previous wallpaper state clean: remove our surfaces.
            destroy_wall();
            return Err(e);
        }
    } else if let Err(e) = present_all() {
        destroy_wall();
        return Err(("decode_failed".into(), e));
    }
    STATE.with(|cell| {
        if let Some(state) = cell.borrow().as_ref() {
            for gpu in state.gpu.iter().filter(|_| !is_video) {
                unsafe {
                    gpu.context.ClearState();
                    gpu.context.Flush();
                }
            }
        }
    });
    {
        let mut state = APP_STATE.lock().unwrap();
        state.path = Some(path.to_string_lossy().to_string());
        state.scaling = scaling.name().to_string();
        state.kind = if is_video { "video".into() } else { "image".into() };
        state.pid = std::process::id();
        state.save();
    }
    Ok(())
}

fn clear_image() {
    destroy_wall();
    let mut state = APP_STATE.lock().unwrap();
    state.path = None;
    state.scaling.clear();
    state.save();
}

fn handle_ipc_requests() {
    loop {
        let request = { IPC_QUEUE.lock().unwrap().pop_front() };
        let Some(request) = request else { break };
        let response = match serde_json::from_str::<Request>(&request.line) {
            Ok(req) if req.v != 1 => err_response("unsupported", "unsupported protocol version"),
            Ok(req) => match req.cmd.as_str() {
                "get_state" | "get_options" => ok_response(),
                "get_diagnostics" => diagnostics_json(),
                "set_options" => {
                    let mut failure: Option<String> = None;
                    if let Some(on) = req.start_with_windows {
                        if let Err(e) = system::set_autostart(on) {
                            failure = Some(e);
                        }
                    }
                    if let Some(on) = req.auto_pause {
                        system::AUTO_PAUSE.store(on, Ordering::Relaxed);
                        let mut st = APP_STATE.lock().unwrap();
                        st.auto_pause = on;
                        st.save();
                        engine_log(&format!("auto-pause -> {} (from GUI)", on));
                    }
                    if let Some(on) = req.pause_battery {
                        system::PAUSE_BATTERY.store(on, Ordering::Relaxed);
                        let mut st = APP_STATE.lock().unwrap();
                        st.pause_battery = on;
                        st.save();
                        engine_log(&format!("pause on battery -> {} (from GUI)", on));
                    }
                    if let Some(on) = req.pause_maximized {
                        system::PAUSE_MAXIMIZED.store(on, Ordering::Relaxed);
                        let mut st = APP_STATE.lock().unwrap();
                        st.pause_maximized = on;
                        st.save();
                        engine_log(&format!("pause when maximized -> {} (from GUI)", on));
                    }
                    let mut scale_changed = false;
                    if let Some(m) = req.scale_mode.as_deref() {
                        if let Some(sc) = Scaling::parse(m) {
                            let mut st = APP_STATE.lock().unwrap();
                            let name = sc.name().to_string();
                            if st.scale_mode != name || st.scaling != name {
                                st.scale_mode = name.clone();
                                if st.path.is_some() { st.scaling = name; }
                                st.save();
                                scale_changed = true;
                            }
                            engine_log(&format!("scaling -> {} (from GUI)", m));
                        }
                    }
                    // Frame rate and render quality: persist, then re-apply the current
                    // wallpaper so the change shows right away.
                    let mut reapply = false;
                    if let Some(f) = req.fps_cap {
                        let f = f.clamp(1, 60);
                        if VIDEO_FPS.swap(f, Ordering::Relaxed) != f { reapply = true; }
                        let mut st = APP_STATE.lock().unwrap();
                        st.fps = f;
                        st.save();
                        engine_log(&format!("fps -> {} (from GUI)", f));
                    }
                    if let Some(q) = req.quality {
                        let q = if q == 1 || q == 3 { q } else { 2 };
                        if SWAP_MODE.swap(q, Ordering::Relaxed) != q { reapply = true; }
                        let mut st = APP_STATE.lock().unwrap();
                        st.quality = q;
                        st.save();
                        engine_log(&format!("quality -> {} (from GUI)", q));
                    }
                    if scale_changed { reapply = true; }
                    if reapply {
                        let cur = {
                            let st = APP_STATE.lock().unwrap();
                            st.path.clone().map(|p| (p, st.scaling.clone()))
                        };
                        if let Some((p, sc)) = cur {
                            if let Err((code, message)) = apply_image(&p, &sc) {
                                failure = Some(format!("{}: {}", code, message));
                            }
                        }
                    }
                    match failure {
                        Some(e) => err_response("failed", &e),
                        None => ok_response(),
                    }
                }
                "set_wallpaper" => {
                    let path = req.path.unwrap_or_default();
                    let scaling = req.scaling.unwrap_or_else(|| {
                        let m = APP_STATE.lock().unwrap().scale_mode.clone();
                        if Scaling::parse(&m).is_some() { m } else { "fill".to_string() }
                    });
                    if let Some(fps) = req.fps_cap {
                        VIDEO_FPS.store(fps.clamp(1, 60), Ordering::Relaxed);
                    }
                    match req.kind.as_deref() {
                        Some("image") | Some("video") | None => match apply_image(&path, &scaling) {
                            Ok(()) => ok_response(),
                            Err((code, message)) => err_response(&code, &message),
                        },
                        Some(other) => err_response("unsupported", &format!("unsupported kind: {}", other)),
                    }
                }
                "clear" => {
                    clear_image();
                    ok_response()
                }
                "shutdown" => {
                    unsafe { PostMessageW(Some(HWND(hidden_ptr())), WM_APP_QUIT, WPARAM(0), LPARAM(0)) };
                    ok_response()
                }
                other => err_response("unsupported", &format!("unknown command: {}", other)),
            },
            Err(e) => err_response("unsupported", &format!("invalid JSON: {}", e)),
        };
        let ok = response.contains("\"ok\":true");
        let code = if ok {
            "ok".to_string()
        } else {
            response
                .split("\"code\":\"")
                .nth(1)
                .and_then(|s| s.split('"').next())
                .unwrap_or("unknown")
                .to_string()
        };
        engine_log(&format!("pipe cmd={} result={}", request.line.split('"').nth(3).unwrap_or("?"), code));
        let (lock, cv) = &*request.reply;
        let mut slot = lock.lock().unwrap();
        *slot = Some(response);
        cv.notify_one();
    }
}

fn hidden_ptr() -> *mut c_void {
    HIDDEN_PTR.load(Ordering::Relaxed) as *mut c_void
}

fn start_pipe_server() {
    std::thread::spawn(|| {
        unsafe {
            let mut descriptor: *mut c_void = std::ptr::null_mut();
            let sddl_text = current_user_sddl();
            eprintln!("engine: pipe SDDL {}", sddl_text);
            let sddl = wide(&sddl_text);
            let ok = ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                std::ptr::null_mut(),
            );
            let mut security = SecurityAttributes {
                length: std::mem::size_of::<SecurityAttributes>() as u32,
                security_descriptor: if ok != 0 { descriptor } else { std::ptr::null_mut() },
                inherit_handle: 0,
            };
            let name = wide(&pipe_name());
            loop {
                let pipe = CreateNamedPipeW(
                    name.as_ptr(),
                    0x00000003, // PIPE_ACCESS_DUPLEX
                    0x00000000, // byte, byte, wait
                    1,
                    65536,
                    65536,
                    0,
                    &security,
                );
                if pipe.is_null() {
                    eprintln!("engine: CreateNamedPipeW failed GetLastError={}", get_last_error());
                    engine_log(&format!("pipe server failed: CreateNamedPipeW GetLastError={}", get_last_error()));
                    break;
                }
                ConnectNamedPipe(pipe, std::ptr::null_mut());
                let mut buf = [0u8; 4096];
                let mut line = Vec::new();
                let mut oversized = false;
                let mut disconnected = false;
                loop {
                    let mut read = 0u32;
                    let ok = ReadFile(
                        pipe,
                        buf.as_mut_ptr(),
                        buf.len() as u32,
                        &mut read,
                        std::ptr::null_mut(),
                    );
                    if ok == 0 || read == 0 {
                        disconnected = true;
                        break;
                    }
                    for byte in &buf[..read as usize] {
                        if *byte == b'\n' {
                            let text = String::from_utf8_lossy(&line).to_string();
                            line.clear();
                            oversized = false;
                            let reply = Arc::new((Mutex::new(None::<String>), Condvar::new()));
                            IPC_QUEUE.lock().unwrap().push_back(IpcRequest { line: text, reply: reply.clone() });
                            PostMessageW(Some(HWND(hidden_ptr())), WM_APP_IPC, WPARAM(0), LPARAM(0));
                            let (lock, cv) = &*reply;
                            let mut result = lock.lock().unwrap();
                            while result.is_none() {
                                result = cv.wait(result).unwrap();
                            }
                            let response = result.take().unwrap();
                            let bytes = response.as_bytes();
                            let mut written = 0u32;
                            WriteFile(pipe, bytes.as_ptr(), bytes.len() as u32, &mut written, std::ptr::null_mut());
                            WriteFile(pipe, b"\n".as_ptr(), 1, &mut written, std::ptr::null_mut());
                        } else {
                            if line.len() >= IPC_LINE_LIMIT {
                                oversized = true;
                            } else {
                                line.push(*byte);
                            }
                        }
                    }
                    if oversized {
                        let response = err_response("unsupported", "line exceeds 64 KiB");
                        let bytes = response.as_bytes();
                        let mut written = 0u32;
                        WriteFile(pipe, bytes.as_ptr(), bytes.len() as u32, &mut written, std::ptr::null_mut());
                        WriteFile(pipe, b"\n".as_ptr(), 1, &mut written, std::ptr::null_mut());
                        line.clear();
                        oversized = false;
                    }
                }
                let _ = disconnected;
                DisconnectNamedPipe(pipe);
                CloseHandle(pipe);
            }
            if !descriptor.is_null() {
                LocalFree(descriptor);
            }
        }
    });
}

// ---------------- main ----------------

fn parse_args() -> Args {
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    let mut out = Args {
        image: None,
        scaling: Scaling::Fill,
        verbose: false,
        quit: false,
        verify_seconds: None,
        present_mode: PresentMode::Once,
    };
    while i < args.len() {
        match args[i].as_str() {
            "--image" => {
                out.image = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--scaling" => {
                if let Some(s) = args.get(i + 1) {
                    out.scaling = Scaling::parse(s).unwrap_or(Scaling::Fill);
                }
                i += 2;
            }
            "--verbose" => {
                out.verbose = true;
                i += 1;
            }
            "--quit" => {
                out.quit = true;
                i += 1;
            }
            "--verify" => {
                out.verify_seconds = Some(
                    args.get(i + 1)
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(10),
                );
                i += 2;
            }
            _ => i += 1,
        }
    }
    out
}

fn quit_other_instance() -> i32 {
    unsafe {
        match FindWindowW(HIDDEN_CLASS, None) {
            Ok(h) if !h.0.is_null() => {
                let _ = PostMessageW(Some(h), WM_APP_QUIT, WPARAM(0), LPARAM(0));
                0
            }
            _ => {
                eprintln!("engine: running instance not found");
                0
            }
        }
    }
}

fn real_main() -> i32 {
    engine_log("engine start");
    let args = parse_args();
    if args.quit {
        return quit_other_instance();
    }
    // Keep the Start with Windows entry pointing at this exe (older versions used rusty_engine.exe).
    if system::autostart_enabled() {
        let _ = system::set_autostart(true);
    }
    VERBOSE.store(args.verbose, Ordering::Relaxed);
    // Experiment switches (no rebuild needed): RUSTY_WARP=0|1 (stills), RUSTY_SWAP=0|1|2, RUSTY_FPS=1..60 (video).
    if let Ok(v) = std::env::var("RUSTY_WARP") { WARP.store(v != "0", Ordering::Relaxed); }
    if let Ok(v) = std::env::var("RUSTY_SWAP") { if let Ok(n) = v.parse::<u32>() { SWAP_MODE.store(n.min(2), Ordering::Relaxed); } }
    if let Ok(v) = std::env::var("RUSTY_FPS") { if let Ok(n) = v.parse::<u32>() { VIDEO_FPS.store(n.clamp(1, 60), Ordering::Relaxed); } }
    unsafe { MAIN_TID.store(GetCurrentThreadId(), Ordering::Relaxed) };

    unsafe {
        let name = wide(MUTEX_NAME);
        let mutex = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
        if mutex.is_null() {
            eprintln!("engine: CreateMutexW failed GetLastError={}", get_last_error());
            return 3;
        }
        if get_last_error() == ERROR_ALREADY_EXISTS.0 as u32 {
            eprintln!("engine: another instance is already running");
            return 3;
        }
    }

    let _com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let startup_image = args.image.clone();
    let mut restore_retry: Option<(String, String, u32, Instant)> = None;
    if let Some(p) = startup_image.as_ref().filter(|p| {
        !video::is_video_ext(&p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase())
    }) {
        if let Err(e) = load_image(p) {
            eprintln!("engine: image error: {}", e);
            return 2;
        }
    }

    if let Err(e) = register_classes() {
        eprintln!("engine: {}", e);
        return 4;
    }

    let hidden = match unsafe {
        CreateWindowExW(
            Default::default(),
            HIDDEN_CLASS,
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
    } {
        Ok(h) => h,
        Err(e) => {
            eprintln!("engine: hidden window failed HRESULT=0x{:08X}", e.code().0);
            return 4;
        }
    };
    HIDDEN_PTR.store(hidden.0 as usize, Ordering::Relaxed);
    ENGINE_PID.store(std::process::id(), Ordering::Relaxed);
    let taskbar = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    TASKBAR_CREATED.store(taskbar, Ordering::Relaxed);

    let mut state = EngineState {
        hidden,
        progman: HWND::default(),
        defview: HWND::default(),
        image: startup_image.clone().unwrap_or_default(),
        scaling: args.scaling,
        surfaces: Vec::new(),
        gpu: Vec::new(),
        present_mode: args.present_mode,
        tray_added: false,
    };
    STATE.with(|cell| *cell.borrow_mut() = Some(state));
    if let Some(image) = startup_image.clone() {
        if let Err((code, message)) =
            apply_image(&image.to_string_lossy(), args.scaling.name())
        {
            eprintln!("engine: startup apply failed {}: {}", code, message);
            destroy_wall();
            return 4;
        }
    } else if let Some(saved) = AppState::load() {
        if std::env::var("RUSTY_FPS").is_err() { VIDEO_FPS.store(saved.fps.clamp(1, 60), Ordering::Relaxed); }
        if std::env::var("RUSTY_SWAP").is_err() { SWAP_MODE.store(if saved.quality == 1 || saved.quality == 3 { saved.quality } else { 2 }, Ordering::Relaxed); }
        APP_STATE.lock().unwrap().fps = VIDEO_FPS.load(Ordering::Relaxed);
        APP_STATE.lock().unwrap().quality = SWAP_MODE.load(Ordering::Relaxed);
        system::AUTO_PAUSE.store(saved.auto_pause, Ordering::Relaxed);
        APP_STATE.lock().unwrap().auto_pause = saved.auto_pause;
        system::PAUSE_BATTERY.store(saved.pause_battery, Ordering::Relaxed);
        system::PAUSE_MAXIMIZED.store(saved.pause_maximized, Ordering::Relaxed);
        {
            let mut st = APP_STATE.lock().unwrap();
            st.pause_battery = saved.pause_battery;
            st.pause_maximized = saved.pause_maximized;
            st.scale_mode = saved.scale_mode.clone();
        }
        if let Some(path) = saved.path {
            if PathBuf::from(&path).exists() {
                if let Err((code, message)) = apply_image(&path, &saved.scaling) {
                    eprintln!("engine: restore failed {}: {}", code, message);
                    engine_log(&format!("restore failed {}: {} (will retry)", code, message));
                    destroy_wall();
                    // At Windows start the desktop may not be ready yet: retry for ~1 minute.
                    restore_retry = Some((path.clone(), saved.scaling.clone(), 0, Instant::now() + Duration::from_secs(3)));
                }
            } else {
                APP_STATE.lock().unwrap().path = None;
                AppState::clear_file();
            }
        }
    }
    add_tray(hidden);
    STATE.with(|cell| {
        if let Some(s) = cell.borrow_mut().as_mut() {
            s.tray_added = true;
        }
    });
    start_pipe_server();
    system::start_watcher();
    *START_PROCS.lock().unwrap() = unsafe { process_snapshot() };
    if let Some(seconds) = args.verify_seconds {
        verify_thread(seconds, hidden.0 as usize);
    }

    vprintln!(
        "engine ready: pid={} image={} scaling={} surfaces={}",
        std::process::id(),
        startup_image
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "idle".to_string()),
        args.scaling.name(),
        STATE.with(|c| c.borrow().as_ref().map(|s| s.surfaces.len()).unwrap_or(0))
    );

    let loop_start = Instant::now();
    let interval = match args.present_mode {
        PresentMode::Once => None,
        PresentMode::Hz1 => Some(Duration::from_secs(1)),
        PresentMode::Hz30 => Some(Duration::from_millis(33)),
    };
    let mut next_present = interval.map(|d| loop_start + d);
    unsafe {
        let mut msg = MSG::default();
        'outer: loop {
            let wait_ms = match next_present {
                Some(t) => t
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .min(100) as u32,
                None => 1000,
            };
            MsgWaitForMultipleObjects(None, false, wait_ms, QS_ALLINPUT);
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'outer;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Some((path, scaling, tries, due)) = restore_retry.clone() {
                if Instant::now() >= due {
                    match apply_image(&path, &scaling) {
                        Ok(()) => {
                            engine_log(&format!("restore retry ok after {} tries", tries + 1));
                            restore_retry = None;
                        }
                        Err((code, message)) => {
                            destroy_wall();
                            if tries + 1 >= 20 {
                                engine_log(&format!("restore gave up: {} {}", code, message));
                                restore_retry = None;
                            } else {
                                restore_retry = Some((path, scaling, tries + 1, Instant::now() + Duration::from_secs(3)));
                            }
                        }
                    }
                }
            }
            if let (Some(t), Some(d)) = (next_present, interval) {
                if Instant::now() >= t {
                    if let Err(e) = present_all() {
                        eprintln!("engine: repeated present failed: {}", e);
                    }
                    next_present = Some(t + d);
                }
            }
        }
    }
    remove_tray();
    destroy_surfaces();
    engine_log("engine exit clean");
    vprintln!("engine quit cleanly");
    unsafe { CoUninitialize() };
    0
}

fn attach_parent_console() {
    // GUI-subsystem binary: no console of its own. When started from a terminal, borrow its console so --verbose and CLI output still show.
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::System::Console::{AttachConsole, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS).is_ok() {
            if let Ok(f) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
                let h = HANDLE(f.as_raw_handle() as *mut c_void);
                let _ = SetStdHandle(STD_OUTPUT_HANDLE, h);
                let _ = SetStdHandle(STD_ERROR_HANDLE, h);
                std::mem::forget(f);
            }
        }
    }
}

/// Entry point of the engine. Used by the GUI exe (`rusty_wallpaper.exe --engine`).
pub fn engine_main() {
    // No console window, ever, unless the user starts the engine from a terminal with a CLI flag.
    let cli = std::env::args().skip(1).any(|a| matches!(a.as_str(), "--verbose" | "--quit" | "--verify"));
    if cli {
        attach_parent_console();
    } else {
        unsafe {
            let _ = windows::Win32::System::Console::FreeConsole();
        }
    }
    let code = real_main();
    std::process::exit(code);
}

#[allow(dead_code)]
fn main() {
    engine_main();
}
