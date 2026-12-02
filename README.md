# Rusty Wallpaper

A small, low-memory animated wallpaper for Windows, written in Rust. It plays a video (or shows an image) behind your desktop icons without changing your Windows wallpaper settings.

Status: v1. It is compiled and used on Windows by its author, but it is early software. Expect rough edges.

## What it does

- Plays video wallpapers: mp4, mkv, webm, mov and other formats Windows can decode (not GIF).
- Shows still images (png, jpg and others).
- Runs as a tray program. The window (GUI) is only needed to pick or change things.
- Aims for low memory: about 50 to 60 MB for the engine with a 1080p video. A 4K video costs more because it has to be decoded at full size.
- Pauses video when a fullscreen app or game is in front, and resumes after.

## How it is built

Two programs:

- `rusty_engine.exe`: the engine. No console window. Lives in the tray (Open, Clear wallpaper, Quit). Draws the wallpaper with Direct3D 11 and decodes video with Windows Media Foundation (GPU decoding when available). Stills use the software renderer (WARP), which uses less RAM.
- `rusty_gui.exe`: the library and settings window, built with [Slint](https://slint.dev). It talks to the engine over a named pipe. If an older engine is still running, the GUI replaces it.

## Build and run (Windows)

You need Rust (stable, MSVC or GNU target).

```
git clone <this repo>
cd rusty-wallpaper
cargo build --release
```

The programs are in `target\release\`: `rusty_engine.exe` and `rusty_gui.exe`. Keep them in the same folder. Start `rusty_gui.exe`, add a video or image, and set it. The GUI starts the engine for you.

Engine command line: `rusty_engine.exe --verbose` (prints details in the terminal you started it from), `rusty_engine.exe --quit` (stops a running engine).

## Settings

- Start with Windows: starts the engine hidden at login and restores your last wallpaper.
- Pause video when a fullscreen app is open: stops decoding while a game or fullscreen video is in front. The last frame stays.
- Frame rate (video): 24, 30 or 60 FPS. Lower uses less CPU and GPU. RAM barely changes.
- Wallpaper quality: High, Medium, Low. The wallpaper is drawn at full, half or quarter of the screen size. Lower uses a bit less RAM and GPU and looks softer.

Choices are saved in `%APPDATA%\RustyWallpaper\state.json` and apply right away.

## Diagnostics

The Diagnostics page updates every second:

- Engine RAM now (private working set) and the peak since the engine started.
- Engine CPU (share of all cores).
- Actual FPS and the chosen cap.
- State (playing, paused, still image, idle) and why.
- Wallpaper file and video size (original and decoded).
- Copy report: copies all of it as text, handy for bug reports.

The engine log is `%LOCALAPPDATA%\RustyWallpaper\engine.log`.

## Tips for low RAM

- Use a 1080p video. `optimize_to_1080p.bat` makes a 1080p H.264 copy (needs ffmpeg: `winget install Gyan.FFmpeg`). Drag a video onto it.
- Set Quality to Medium and FPS to 24 or 30.

## Honest notes

- Windows only. Needs Windows 10 or 11 with Direct3D 11.
- The engine memory numbers depend on your GPU, driver and video. Treat the 50 MB goal as a target, not a promise.
- GPU usage is not shown in Diagnostics.
- HDR video is shown without tone mapping.
- Multi-monitor and unusual codecs have had little testing.
- The pause reason is only "fullscreen app in front". There is no battery pause.
- Environment switches for experiments: `RUSTY_WARP`, `RUSTY_SWAP`, `RUSTY_FPS`, `RUSTY_DOWNSCALE`, `RUSTY_LOOP`.

## Project layout

- `rusty_engine/`: tray engine, video, system helpers.
- `rusty_gui/`: Slint GUI (`ui/` has the screens and the theme).
- `assets/`: the app logo (`rusty-wallpaper-logo-1024.png`), the Windows icon (`rusty-wallpaper.ico`), a 256 px window icon, and `icon_res.rs` (build helper). The build embeds the .ico as the exe icon and the tray icon, so you do not need an icon tool.
- `docs/changelog/`: notes from each development step.

## License

GNU General Public License, version 3 or (at your option) any later version (GPL-3.0-or-later). See `LICENSE`.

Copyright (C) 2026 Kareem Ahmed. This program is free software: you can redistribute it and/or modify it under the terms of the GPL. It comes with ABSOLUTELY NO WARRANTY.
