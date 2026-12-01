# Rusty Wallpaper v2 (E2: video wallpapers)

What changed
- NEW rusty_engine/src/video.rs: plays video behind the icons. Media Foundation decodes (hardware/DXVA when available), the D3D11 video processor scales to the swap chain. Loops, muted, 30 fps cap (set_wallpaper accepts "fps_cap" 1-60).
- Formats: mp4 m4v mov mkv webm avi wmv asf 3gp mpg mpeg ts m2ts. Windows decodes H.264 out of the box; VP9/AV1 need the Microsoft Store codec extensions, HEVC needs its extension. If a file can't be decoded the engine answers "unsupported: ... on this PC" and the GUI shows it. GIF is not supported (convert to mp4).
- RAM rules from your spec: input view released after every Blt; frame drops above the cap; decoder never released; on error the last frame stays.
- main.rs: WARP default is now false (real GPU). If no hardware GPU, it falls back to WARP automatically. D3D device created with VIDEO_SUPPORT. set_wallpaper kind "video" works; state.json remembers kind; restore at launch works for videos. destroy_surfaces stops the video threads first.
- GUI: video cards now apply through the engine (the "Video playback comes in the next update" block is gone), file dialog lists all video extensions, ipc sends kind=video by extension.

NOT tested (no Windows here): everything at runtime. Only compiled (cargo check + release cross-build with zig, x86_64-pc-windows-gnu). Memory (<50 MB), smoothness, looping, behind-the-icons placement, multi-monitor (one decoder per monitor, so RAM grows per monitor) all need your check.
Added Cargo features (no new crates): windows Win32_Media_MediaFoundation, Win32_System_Com_StructuredStorage, Win32_System_Variant in rusty_engine.

How to test
1. Run build\rusty_gui.exe (keep rusty_engine.exe in the same folder). Add an H.264 mp4 and click it.
2. Check Task Manager > rusty_engine.exe > Private working set after 1-2 minutes: should stay flat, ~40-50 MB.
3. Try an mkv/webm. Try a bad file: you should see an "unsupported" message and the old wallpaper state stay clean.
Quick engine-only test: rusty_engine.exe --image C:\path\video.mp4 --verbose ; stop with rusty_engine.exe --quit
Known risk: if the video doesn't draw, send me rusty_engine log (%APPDATA%\RustyWallpaper or the verbose output).
