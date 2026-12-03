#![windows_subsystem = "windows"]
mod ipc;
mod library;
mod mock_data;
#[path = "../../rusty_engine/src/main.rs"]
#[allow(dead_code, unused, non_snake_case)]
mod engine;

slint::include_modules!();

static DIAG_REPORT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static DIAG_CPU: std::sync::Mutex<f64> = std::sync::Mutex::new(0.0);

fn copy_to_clipboard(text: &str) -> bool {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let child = Command::new("clip").stdin(Stdio::piped()).creation_flags(0x0800_0000).spawn();
    match child {
        Ok(mut c) => {
            if let Some(mut si) = c.stdin.take() {
                let _ = si.write_all(text.as_bytes());
            }
            c.wait().map(|s| s.success()).unwrap_or(false)
        }
        Err(_) => false,
    }
}

fn apply_diag(app: &App, d: &serde_json::Value) {
    let f = |k: &str| d.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
    let s = |k: &str| d.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let b = |k: &str| d.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    let ram = f("ram_mb");
    let peak = f("ram_peak_mb").max(ram);
    let mut cpu = f("cpu_pct");
    {
        let mut last = DIAG_CPU.lock().unwrap();
        if cpu < 0.0 { cpu = *last; } else { *last = cpu; }
    }
    let kind = s("kind");
    let paused = b("paused");
    let (sw, sh, dw, dh) = (f("src_w") as u32, f("src_h") as u32, f("dec_w") as u32, f("dec_h") as u32);
    let video_line = if kind == "video" && sw > 0 {
        if (sw, sh) == (dw, dh) { format!("{}x{}", sw, sh) } else { format!("{}x{} decoded at {}x{}", sw, sh, dw, dh) }
    } else if kind == "image" {
        "still image".to_string()
    } else {
        "none".to_string()
    };
    let fps = f("fps");
    let fps_text = if kind == "video" && !paused && fps > 0.0 { format!("{:.0}", fps) } else if kind == "video" && paused { "paused".to_string() } else { "-".to_string() };
    let quality = match f("quality") as u32 { 1 => "Medium", 3 => "Low", _ => "High" };
    let state = s("state");
    let reason = s("reason");
    let file = s("file");
    app.set_diag_ram(SharedString::from(format!("{:.0}", ram)));
    app.set_diag_peak(SharedString::from(format!("peak {:.0} MB", peak)));
    app.set_diag_cpu(SharedString::from(format!("{:.1}", cpu.max(0.0))));
    app.set_diag_fps(SharedString::from(fps_text.clone()));
    app.set_diag_fps_sub(SharedString::from(format!("cap {} FPS", f("fps_cap") as u32)));
    app.set_diag_state(SharedString::from(state.clone()));
    app.set_diag_reason(SharedString::from(reason.clone()));
    app.set_diag_video(SharedString::from(video_line.clone()));
    app.set_diag_file(SharedString::from(file.clone()));
    app.set_diag_ok(!paused && kind == "video");
    app.set_diag_paused(paused);
    app.set_diag_goal(ram > 0.0 && peak <= 60.0);
    let report = format!(
        "Rusty Wallpaper diagnostics\r\nState: {}\r\nWhy: {}\r\nWallpaper: {} ({})\r\nVideo: {}\r\nActual FPS: {} (cap {})\r\nQuality: {}\r\nAuto-pause on fullscreen: {}\r\nEngine RAM now (private working set): {:.1} MB\r\nEngine RAM peak (private working set): {:.1} MB\r\nEngine private bytes: {:.1} MB\r\nPeak working set: {:.1} MB\r\nEngine CPU: {:.1} %\r\nGPU: not measured\r\n",
        state, reason, file, kind, video_line, fps_text, f("fps_cap") as u32, quality,
        if b("auto_pause") { "on" } else { "off" }, ram, peak, f("private_bytes_mb"), f("peak_ws_mb"), cpu.max(0.0)
    );
    *DIAG_REPORT.lock().unwrap() = report;
}

use library::{ComGuard, LibraryItem, LibraryState, SetWallpaperResult, ThumbResult};
use mock_data::WallpaperData;
use slint::{Image, ModelRc, SharedString, VecModel};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PLACEHOLDER_PALETTES: [[u32; 3]; 8] = [
    [0xff7a3d, 0xffb56b, 0x6b2d5c],
    [0x3b1d6e, 0x9b5de5, 0x00bbf9],
    [0x0b3d5c, 0x2ec4b6, 0xb8f3d2],
    [0x101a33, 0x2b5c9b, 0xf4a261],
    [0x1b4332, 0x40916c, 0xb7e4c7],
    [0xc97b3c, 0xe8b56d, 0x7a3b2e],
    [0x04345c, 0x118ab2, 0x8ecae6],
    [0x150e28, 0x6b4fd1, 0x2f5ec2],
];

type State = Arc<Mutex<LibraryState>>;
type Thumbs = Arc<Mutex<HashMap<i64, ThumbResult>>>;

fn set_status(weak: slint::Weak<App>, text: String) {
    let clear_weak = weak.clone();
    let clear_text = text.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(app) = weak.upgrade() {
            app.set_apply_status(slint::SharedString::from(text.as_str()));
        }
    });
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = clear_weak.upgrade() {
                if app.get_apply_status().as_str() == clear_text.as_str() {
                    app.set_apply_status(slint::SharedString::from(""));
                }
            }
        });
    });
}

fn placeholder_colors(id: i64) -> [u32; 3] {
    PLACEHOLDER_PALETTES[(id.unsigned_abs() % 8) as usize]
}

fn to_ui(item: &LibraryItem) -> Wallpaper {
    let colors = placeholder_colors(item.id);
    Wallpaper {
        id: item.id as i32,
        title: SharedString::from(item.title.as_str()),
        caption: SharedString::from(item.caption.as_str()),
        kind: SharedString::from(item.kind.as_str()),
        c1: mock_data::color(colors[0]),
        c2: mock_data::color(colors[1]),
        c3: mock_data::color(colors[2]),
        thumb: Image::default(),
        missing: item.missing,
        added: item.added as i32,
    }
}

fn mock_to_ui(item: &WallpaperData, index: usize) -> Wallpaper {
    Wallpaper {
        id: item.id,
        title: SharedString::from(item.title),
        caption: SharedString::from(item.caption),
        kind: SharedString::from(item.kind),
        c1: mock_data::color(item.colors[0]),
        c2: mock_data::color(item.colors[1]),
        c3: mock_data::color(item.colors[2]),
        thumb: Image::default(),
        missing: false,
        added: -(index as i32),
    }
}

fn image_from_rgba(result: &ThumbResult) -> Image {
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(result.width, result.height);
    buffer.make_mut_bytes().copy_from_slice(&result.rgba);
    Image::from_rgba8(buffer)
}

fn refresh(app: &App, state: &State, thumbs: &Thumbs, mock_on: bool) {
    let needle = app.get_query().trim().to_lowercase();
    let chip = app.get_chip().to_string();
    let sort = app.get_sort_order().to_string();
    let cached = thumbs.lock().unwrap();
    let current = state.lock().unwrap();

    let mut list: Vec<Wallpaper> = Vec::new();
    for item in &current.items {
        let mut row = to_ui(item);
        if library::is_missing(item) {
            row.missing = true;
            row.caption = SharedString::from("Missing");
        }
        if let Some(result) = cached.get(&item.id) {
            if result.rgba.len() == (result.width * result.height * 4) as usize {
                row.thumb = image_from_rgba(result);
            }
            row.caption = SharedString::from(result.caption.as_str());
        }
        list.push(row);
    }
    if mock_on {
        for (index, item) in mock_data::all().iter().enumerate() {
            list.push(mock_to_ui(item, index));
        }
    }
    drop(current);
    drop(cached);

    list.retain(|row| {
        // Chips are All / Video / Image per the design spec. GIFs are still
        // images (Windows renders only the first frame), so they belong under
        // the Image chip too; "Video" stays exclusive to MP4/WebM.
        let kind_ok = chip == "All"
            || (chip == "Image" && (row.kind.as_str() == "Image" || row.kind.as_str() == "Gif"))
            || (chip == "Video" && row.kind.as_str() == "Video")
            || row.kind.as_str() == chip;
        let query_ok = needle.is_empty()
            || row.title.to_lowercase().contains(&needle)
            || row.caption.to_lowercase().contains(&needle);
        kind_ok && query_ok
    });
    match sort.as_str() {
        "Kind" => list.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.title.cmp(&b.title))),
        "Date added" => list.sort_by(|a, b| b.added.cmp(&a.added).then(a.title.cmp(&b.title))),
        _ => list.sort_by(|a, b| a.title.cmp(&b.title)),
    }
    app.set_wallpapers(ModelRc::new(VecModel::from(list)));
}

const PREPARING_TIMEOUT: Duration = Duration::from_secs(15);

fn start_decodes(app: &App, state: &State, thumbs: &Thumbs, items: &[LibraryItem], mock_on: bool) {
    for item in items.iter().cloned() {
        if item.missing {
            continue;
        }
        let watchdog_item = item.clone();
        let watchdog_state = state.clone();
        let watchdog_thumbs = thumbs.clone();
        let weak = app.as_weak();
        let state = state.clone();
        let thumbs = thumbs.clone();
        std::thread::spawn(move || {
            let outcome = if let Some((rgba, width, height)) =
                library::load_cached_thumbnail(&item.thumb)
            {
                Ok(ThumbResult {
                    id: item.id,
                    caption: item.caption.clone(),
                    width,
                    height,
                    rgba,
                })
            } else {
                library::decode_thumbnail(&item)
            };

            let id = item.id;
            let _ = slint::invoke_from_event_loop(move || {
                // The weak handle is upgraded on the UI thread, not when the
                // worker closure is created. If the window is gone, log it.
                let Some(app) = weak.upgrade() else {
                    eprintln!("decode result dropped: window gone for id {}", id);
                    return;
                };
                match outcome {
                    Ok(result) => {
                        let caption = result.caption.clone();
                        let mut current = state.lock().unwrap();
                        if let Some(entry) = current.items.iter_mut().find(|entry| entry.id == result.id) {
                            entry.caption = caption.clone();
                        }
                        library::save(&current);
                        drop(current);
                        thumbs.lock().unwrap().insert(result.id, result);
                        eprintln!("decode applied: id {} caption {}", id, caption);
                    }
                    Err(message) => {
                        eprintln!("{}", message);
                        let result = ThumbResult {
                            id,
                            caption: "Preview unavailable".to_string(),
                            width: library::THUMB_WIDTH,
                            height: library::THUMB_HEIGHT,
                            rgba: Vec::new(),
                        };
                        let mut current = state.lock().unwrap();
                        if let Some(entry) = current.items.iter_mut().find(|entry| entry.id == id) {
                            entry.caption = result.caption.clone();
                        }
                        library::save(&current);
                        drop(current);
                        thumbs.lock().unwrap().insert(id, result);
                        eprintln!("decode applied (failure): id {} caption Preview unavailable", id);
                    }
                }
                refresh(&app, &state, &thumbs, mock_on);
            });
        });

        // Watchdog: flag any item still showing "preparing" after 15 s.
        std::thread::spawn(move || {
            std::thread::sleep(PREPARING_TIMEOUT);
            let stuck = {
                // Same lock order as refresh(): thumbs, then state.
                let cached = watchdog_thumbs.lock().unwrap();
                let current = watchdog_state.lock().unwrap();
                current
                    .items
                    .iter()
                    .find(|entry| entry.id == watchdog_item.id)
                    .is_some_and(|entry| entry.caption.contains("preparing"))
                    && !cached.contains_key(&watchdog_item.id)
            };
            if stuck {
                eprintln!(
                    "stuck in preparing >15s: id {} path {}",
                    watchdog_item.id, watchdog_item.path
                );
            }
        });
    }
}

fn main() -> Result<(), slint::PlatformError> {
    // Hidden engine mode: same exe, no window, tray icon only.
    if std::env::args().skip(1).any(|a| a == "--engine") {
        engine::engine_main();
        return Ok(());
    }
    // Single-instance focus: a second GUI launch restores/focuses the first
    // window and exits. Uses the window title; no extra dependency.
    unsafe {
        let existing = windows::Win32::UI::WindowsAndMessaging::FindWindowW(
            None,
            windows::core::w!("Rusty Wallpaper"),
        )
        .ok();
        if let Some(hwnd) = existing {
            if !hwnd.0.is_null() {
                windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                    hwnd,
                    windows::Win32::UI::WindowsAndMessaging::SW_RESTORE,
                );
                windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
                return Ok(());
            }
        }
    }
    let _com = ComGuard::new();

    let args_vec: Vec<String> = std::env::args().collect();
    let no_sidebar_blur = args_vec.iter().any(|arg| arg == "--no-sidebar-blur" || arg == "--no-blur");
    let no_toolbar_blur = args_vec.iter().any(|arg| arg == "--no-toolbar-blur" || arg == "--no-blur");
    let use_mock = args_vec.iter().any(|arg| arg == "--mock");
    let reset = args_vec.iter().any(|arg| arg == "--reset-library");

    let mut auto_close: Option<u64> = None;
    let mut bench_scroll: Option<u64> = None;
    let mut verify_add = false;
    let mut add_paths: Vec<PathBuf> = Vec::new();
    let mut args = std::env::args();
    args.next();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--auto-close" => auto_close = args.next().and_then(|v| v.parse().ok()),
            "--bench-scroll" => bench_scroll = args.next().and_then(|v| v.parse().ok()),
            "--verify-add" => verify_add = true,
            "--add" => {
                if let Some(value) = args.next() {
                    add_paths.push(PathBuf::from(value));
                }
            }
            _ => {
                if let Some(v) = arg.strip_prefix("--auto-close=") {
                    auto_close = v.parse().ok();
                } else if let Some(v) = arg.strip_prefix("--bench-scroll=") {
                    bench_scroll = v.parse().ok();
                } else if let Some(v) = arg.strip_prefix("--add=") {
                    add_paths.push(PathBuf::from(v));
                }
            }
        }
    }

    slint::BackendSelector::new()
        .renderer_name("femtovg".into())
        .select()?;

    if reset {
        library::reset();
    }
    let mut loaded = library::load();
    library::save(&loaded);
    if !add_paths.is_empty() {
        library::add_paths(&mut loaded, &add_paths);
    }
    let state: State = Arc::new(Mutex::new(loaded));
    let thumbs: Thumbs = Arc::new(Mutex::new(HashMap::new()));
    let mock_on = use_mock;

    let app = App::new()?;
    if no_sidebar_blur {
        app.set_sidebar_blur(0.0);
    }
    if no_toolbar_blur {
        app.set_toolbar_blur(0.0);
    }
    app.set_library_empty(state.lock().unwrap().items.is_empty() && !mock_on);
    app.set_active_id(state.lock().unwrap().active_id as i32);
    if verify_add {
        // Exercise the rebuild path: decode results must land while a chip
        // filter and non-default sort are active.
        app.set_chip(SharedString::from("Video"));
        app.set_sort_order(SharedString::from("Kind"));
    }
    // Newer Settings rows (pause on battery / maximized, scaling): the engine keeps the values.
    fn apply_extra(app: &App, state: &serde_json::Value) {
        app.set_opt_pause_battery(state.get("pause_battery").and_then(|v| v.as_bool()).unwrap_or(false));
        app.set_opt_pause_maximized(state.get("pause_maximized").and_then(|v| v.as_bool()).unwrap_or(false));
        let idx = match state.get("scale_mode").and_then(|v| v.as_str()).unwrap_or("fill") {
            "fit" => 1,
            "stretch" => 2,
            "center" => 3,
            _ => 0,
        };
        app.set_opt_scale(idx);
    }
    // Settings page: the engine is the single source of truth (registry + state.json),
    // so the tray menu and this page always agree. Re-read every time the page opens.
    {
        let weak = app.as_weak();
        app.on_settings_opened(move || {
            let weak = weak.clone();
            std::thread::spawn(move || {
                let result = ipc::options(None, None);
                let perf = ipc::perf_options(None, None);
                let extra = ipc::get_state();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        if let Ok(st) = extra { apply_extra(&app, &st); }
                        if let Ok((f, q)) = perf {
                            app.set_opt_fps(f as i32);
                            app.set_opt_quality(q as i32);
                        }
                        match result {
                            Ok((autostart, pause)) => {
                                app.set_opt_start_with_windows(autostart);
                                app.set_opt_pause_fullscreen(pause);
                                app.set_opt_status(SharedString::from(""));
                            }
                            Err(e) => app.set_opt_status(SharedString::from(format!("Engine not reachable: {}", e))),
                        }
                    }
                });
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_pause_on_battery_toggled(move |on| {
            let weak = weak.clone();
            std::thread::spawn(move || {
                let r = ipc::set_option("pause_battery", serde_json::json!(on));
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        match r {
                            Ok(st) => { apply_extra(&app, &st); app.set_opt_status(SharedString::from("")); }
                            Err(e) => app.set_opt_status(SharedString::from(format!("Couldn't change it: {}", e))),
                        }
                    }
                });
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_pause_on_maximized_toggled(move |on| {
            let weak = weak.clone();
            std::thread::spawn(move || {
                let r = ipc::set_option("pause_maximized", serde_json::json!(on));
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        match r {
                            Ok(st) => { apply_extra(&app, &st); app.set_opt_status(SharedString::from("")); }
                            Err(e) => app.set_opt_status(SharedString::from(format!("Couldn't change it: {}", e))),
                        }
                    }
                });
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_scale_selected(move |v| {
            let weak = weak.clone();
            let name = match v { 1 => "fit", 2 => "stretch", 3 => "center", _ => "fill" };
            std::thread::spawn(move || {
                let r = ipc::set_option("scale_mode", serde_json::json!(name));
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        match r {
                            Ok(st) => { apply_extra(&app, &st); app.set_opt_status(SharedString::from("")); }
                            Err(e) => app.set_opt_status(SharedString::from(format!("Couldn't change it: {}", e))),
                        }
                    }
                });
            });
        });
    }
    app.on_quit_engine(|| {
        std::thread::spawn(|| ipc::quit_engine());
    });
    {
        let weak = app.as_weak();
        app.on_start_with_windows_toggled(move |on| {
            let weak = weak.clone();
            std::thread::spawn(move || {
                let result = ipc::options(Some(on), None);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        match result {
                            Ok((autostart, pause)) => {
                                app.set_opt_start_with_windows(autostart);
                                app.set_opt_pause_fullscreen(pause);
                                app.set_opt_status(SharedString::from(""));
                            }
                            Err(e) => {
                                app.set_opt_start_with_windows(!on);
                                app.set_opt_status(SharedString::from(format!("Couldn't change it: {}", e)));
                            }
                        }
                    }
                });
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_pause_on_fullscreen_toggled(move |on| {
            let weak = weak.clone();
            std::thread::spawn(move || {
                let result = ipc::options(None, Some(on));
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        match result {
                            Ok((autostart, pause)) => {
                                app.set_opt_start_with_windows(autostart);
                                app.set_opt_pause_fullscreen(pause);
                                app.set_opt_status(SharedString::from(""));
                            }
                            Err(e) => {
                                app.set_opt_pause_fullscreen(!on);
                                app.set_opt_status(SharedString::from(format!("Couldn't change it: {}", e)));
                            }
                        }
                    }
                });
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_fps_selected(move |v| {
            let weak = weak.clone();
            std::thread::spawn(move || {
                let result = ipc::perf_options(Some(v as u32), None);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        match result {
                            Ok((f, q)) => {
                                app.set_opt_fps(f as i32);
                                app.set_opt_quality(q as i32);
                                app.set_opt_status(SharedString::from(""));
                            }
                            Err(e) => app.set_opt_status(SharedString::from(format!("Couldn't change it: {}", e))),
                        }
                    }
                });
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_quality_selected(move |v| {
            let weak = weak.clone();
            std::thread::spawn(move || {
                let result = ipc::perf_options(None, Some(v as u32));
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        match result {
                            Ok((f, q)) => {
                                app.set_opt_fps(f as i32);
                                app.set_opt_quality(q as i32);
                                app.set_opt_status(SharedString::from(""));
                            }
                            Err(e) => app.set_opt_status(SharedString::from(format!("Couldn't change it: {}", e))),
                        }
                    }
                });
            });
        });
    }
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        static BUSY: AtomicBool = AtomicBool::new(false);
        let weak = app.as_weak();
        app.on_diagnostics_refresh(move || {
            if BUSY.swap(true, Ordering::SeqCst) {
                return;
            }
            let weak = weak.clone();
            std::thread::spawn(move || {
                let result = ipc::diagnostics();
                let _ = slint::invoke_from_event_loop(move || {
                    BUSY.store(false, Ordering::SeqCst);
                    let Some(app) = weak.upgrade() else { return };
                    match result {
                        Ok(d) => apply_diag(&app, &d),
                        Err(e) => {
                            app.set_diag_ok(false);
                            app.set_diag_state(SharedString::from("Engine not reachable"));
                            app.set_diag_reason(SharedString::from(e));
                        }
                    }
                });
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_diagnostics_copy(move || {
            let text = DIAG_REPORT.lock().unwrap().clone();
            let weak = weak.clone();
            std::thread::spawn(move || {
                let ok = copy_to_clipboard(&text);
                let label = if ok { "Copied" } else { "Copy failed" };
                let w2 = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = w2.upgrade() { app.set_diag_copy_label(SharedString::from(label)); }
                });
                std::thread::sleep(std::time::Duration::from_secs(2));
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() { app.set_diag_copy_label(SharedString::from("Copy report")); }
                });
            });
        });
    }
    refresh(&app, &state, &thumbs, mock_on);

    let initial: Vec<LibraryItem> = state.lock().unwrap().items.clone();
    start_decodes(&app, &state, &thumbs, &initial, mock_on);

    if verify_add {
        // Dev-only regression check: wait for every non-missing item to get a
        // ThumbResult in the same process, then report and quit.
        let verify_state = state.clone();
        let verify_thumbs = thumbs.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            loop {
                let pending = {
                    // Same lock order as refresh(): thumbs, then state.
                    let cached = verify_thumbs.lock().unwrap();
                    let current = verify_state.lock().unwrap();
                    current
                        .items
                        .iter()
                        .filter(|item| !item.missing && !cached.contains_key(&item.id))
                        .count()
                };
                if pending == 0 || started.elapsed() > Duration::from_secs(30) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let mut failed = false;
            {
                let cached = verify_thumbs.lock().unwrap();
                let current = verify_state.lock().unwrap();
                for item in &current.items {
                    let thumb = cached.get(&item.id);
                    let caption = thumb
                        .map(|result| result.caption.as_str())
                        .unwrap_or(item.caption.as_str());
                    let has_thumb = thumb.is_some();
                    if caption.contains("preparing") || (!item.missing && !has_thumb) {
                        failed = true;
                    }
                    println!(
                        "verify-add id={} title={} caption={} thumb={} rgba={}",
                        item.id,
                        item.title,
                        caption,
                        has_thumb,
                        thumb.map(|result| result.rgba.len()).unwrap_or(0)
                    );
                }
            }
            println!("verify-add result: {}", if failed { "FAIL" } else { "OK" });
            let _ = slint::invoke_from_event_loop(|| {
                let _ = slint::quit_event_loop();
            });
        });
    }

    {
        let weak = app.as_weak();
        let state = state.clone();
        let thumbs = thumbs.clone();
        app.on_query_changed(move |_| {
            if let Some(app) = weak.upgrade() {
                refresh(&app, &state, &thumbs, mock_on);
            }
        });
    }
    {
        let weak = app.as_weak();
        let state = state.clone();
        let thumbs = thumbs.clone();
        app.on_chip_changed(move |kind| {
            if let Some(app) = weak.upgrade() {
                app.set_chip(kind);
                refresh(&app, &state, &thumbs, mock_on);
            }
        });
    }
    {
        let weak = app.as_weak();
        let state = state.clone();
        let thumbs = thumbs.clone();
        app.on_sort_toggled(move || {
            if let Some(app) = weak.upgrade() {
                let next = match app.get_sort_order().as_str() {
                    "Name" => "Kind",
                    "Kind" => "Date added",
                    _ => "Name",
                };
                app.set_sort_order(SharedString::from(next));
                refresh(&app, &state, &thumbs, mock_on);
            }
        });
    }
    {
        let weak = app.as_weak();
        let state = state.clone();
        app.on_card_clicked(move |id| {
            let Some(app) = weak.upgrade() else { return };
            let (item_opt, previous_id) = {
                let current = state.lock().unwrap();
                (
                    current.items.iter().find(|item| item.id == id as i64).cloned(),
                    current.active_id,
                )
            };
            let Some(item) = item_opt else { return };
            app.set_active_id(id);
            {
                let mut current = state.lock().unwrap();
                current.active_id = id as i64;
                library::save(&current);
            }
            let apply_state = state.clone();
            let apply_weak = weak.clone();
            let status_weak = weak.clone();
            std::thread::spawn(move || {
                #[cfg(feature = "legacy_apply")]
                let outcome: Result<(), String> = match library::set_desktop_wallpaper(&item) {
                    SetWallpaperResult::AppliedImage
                    | SetWallpaperResult::AppliedGifFirstFrame => Ok(()),
                    SetWallpaperResult::AppliedPoster => Err("video poster (legacy)".into()),
                    SetWallpaperResult::Missing => Err("file missing".into()),
                    SetWallpaperResult::Failed => Err("apply failed".into()),
                };
                #[cfg(not(feature = "legacy_apply"))]
                let outcome: Result<(), String> = match ipc::request(
                    "set_wallpaper",
                    Some(&item.path),
                    None,
                ) {
                    Ok(value) if value.get("ok").and_then(|v| v.as_bool()) == Some(true) => Ok(()),
                    Ok(value) => Err(ipc::error_message(&value).unwrap_or_else(|| "unknown error".into())),
                    Err(e) => Err(e),
                };
                let status = match outcome {
                    Ok(()) => format!("Applied: {}", item.title),
                    Err(e) => {
                        let mut current = apply_state.lock().unwrap();
                        current.active_id = previous_id;
                        library::save(&current);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(app) = apply_weak.upgrade() {
                                app.set_active_id(previous_id as i32);
                            }
                        });
                        format!("Couldn't apply: {}", e)
                    }
                };
                eprintln!("{}", status);
                set_status(status_weak, status);
            });
        });
    }
    {
        let weak = app.as_weak();
        let state = state.clone();
        let thumbs = thumbs.clone();
        app.on_add_wallpaper(move || {
            let paths = library::open_file_dialog();
            if paths.is_empty() {
                return;
            }
            // ROOT CAUSE: the old code collected `known` AFTER add_paths(), so
            // every newly added id was already "known" and `new_items` was
            // empty. No decode was ever started; only the next launch decoded
            // them from library.json. Snapshot ids before the insert.
            let known_before: HashSet<i64> = state
                .lock()
                .unwrap()
                .items
                .iter()
                .map(|item| item.id)
                .collect();
            library::add_paths(&mut state.lock().unwrap(), &paths);
            let Some(app) = weak.upgrade() else { return };
            let new_items: Vec<LibraryItem> = {
                let current = state.lock().unwrap();
                current
                    .items
                    .iter()
                    .filter(|item| !known_before.contains(&item.id))
                    .cloned()
                    .collect()
            };
            // Also retry any older row still stuck in "preparing".
            let new_ids: HashSet<i64> = new_items.iter().map(|item| item.id).collect();
            let retry_items: Vec<LibraryItem> = {
                let current = state.lock().unwrap();
                let cached = thumbs.lock().unwrap();
                current
                    .items
                    .iter()
                    .filter(|item| {
                        !new_ids.contains(&item.id)
                            && item.caption.contains("preparing")
                            && !cached.contains_key(&item.id)
                    })
                    .cloned()
                    .collect()
            };
            app.set_library_empty(state.lock().unwrap().items.is_empty() && !mock_on);
            start_decodes(&app, &state, &thumbs, &new_items, mock_on);
            start_decodes(&app, &state, &thumbs, &retry_items, mock_on);
            refresh(&app, &state, &thumbs, mock_on);
        });
    }
    {
        let weak = app.as_weak();
        let state = state.clone();
        let thumbs = thumbs.clone();
        app.on_rename_submitted(move |id, title| -> bool {
            let Some(app) = weak.upgrade() else { return false };
            let mut current = state.lock().unwrap();
            let accepted = library::rename(&mut current, id as i64, &title).is_ok();
            if accepted {
                library::save(&current);
            }
            drop(current);
            if accepted {
                refresh(&app, &state, &thumbs, mock_on);
            } else {
                // Brief red outline, then clear it from the UI thread.
                app.set_invalid_rename_id(id);
                let weak = app.as_weak();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(900));
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(app) = weak.upgrade() {
                            app.set_invalid_rename_id(-1);
                        }
                    });
                });
            }
            accepted
        });
    }
    {
        let weak = app.as_weak();
        let state = state.clone();
        let thumbs = thumbs.clone();
        app.on_remove_confirmed(move |id| {
            let Some(app) = weak.upgrade() else { return };
            let (active, was_active) = {
                let mut current = state.lock().unwrap();
                let was_active = current.active_id == id as i64;
                match library::remove(&mut current, id as i64) {
                    Ok(()) => {
                        library::save(&current);
                        (current.active_id, was_active)
                    }
                    Err(message) => {
                        eprintln!("remove item {}: {}", id, message);
                        return;
                    }
                }
            };
            thumbs.lock().unwrap().remove(&(id as i64));
            app.set_active_id(active as i32);
            app.set_library_empty(state.lock().unwrap().items.is_empty() && !mock_on);
            refresh(&app, &state, &thumbs, mock_on);
            if was_active {
                std::thread::spawn(|| {
                    let _ = ipc::request("clear", None, None);
                });
            }
        });
    }

    if let Some(seconds) = bench_scroll {
        let weak = app.as_weak();
        std::thread::spawn(move || {
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(seconds) {
                let t = started.elapsed().as_secs_f32();
                let y = ((t * std::f32::consts::PI).sin() * 0.5 + 0.5) * 700.0;
                let weak = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        app.set_scroll_y(-y);
                    }
                });
                std::thread::sleep(Duration::from_millis(16));
            }
        });
    }

    if let Some(seconds) = auto_close {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(seconds));
            let _ = slint::invoke_from_event_loop(|| {
                let _ = slint::quit_event_loop();
            });
        });
    }

    app.run()
}
