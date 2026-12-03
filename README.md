# Rusty Wallpaper

A small, low-memory animated wallpaper for Windows, written in Rust. It plays a video (or shows an image) behind your desktop icons without changing your Windows wallpaper settings.

Status: v3.4. It is compiled and used on Windows by its author, but it is early software. Expect rough edges.

## What it does

- Plays video wallpapers: mp4, mkv, webm, mov and other formats Windows can decode (not GIF).
- Shows still images (png, jpg and others).
- Runs as a tray program. The window (GUI) is only needed to pick or change things.
- Aims for low memory: about 50 to 60 MB for the engine with a 1080p video. A 4K video costs more because it has to be decoded at full size.
- Pauses video when a fullscreen app or game is in front, and resumes after. Optional: pause on battery, pause when a window is maximized.

## How it is built

One program, `rusty_wallpaper.exe`. It holds both parts:

- The engine: runs hidden in the background (tray icon only, no window). Started with the `--engine` flag. Draws the wallpaper with Direct3D 11 and decodes video with Windows Media Foundation (GPU decoding when available). Stills use the software renderer (WARP), which uses less RAM.
- The app window (GUI): the library and settings, built with [Slint](https://slint.dev). It talks to the engine over a named pipe. If an older engine is still running, the app replaces it.

## Build and run (Windows)

You need Rust (stable, MSVC or GNU target).

```
git clone <this repo>
cd rusty-wallpaper
cargo build --release
```

The program is `target\release\rusty_wallpaper.exe`. Start it, add a video or image, and set it. The app starts the hidden engine for you. Closing the window keeps the wallpaper playing.

Engine command line: `rusty_wallpaper.exe --engine --verbose` (prints details in the terminal you started it from), `rusty_wallpaper.exe --engine --quit` (stops a running engine).

## Settings

General
- Start with Windows: starts the engine hidden at login and restores your last wallpaper.

Playback
- Pause when a fullscreen app is open: stops decoding while a game or fullscreen video is in front. The last frame stays.
- Pause on battery (off by default): stops the video on battery power or when Battery Saver is on.
- Pause when a window is maximized (off by default).

Picture
- Wallpaper scaling: Fill, Fit, Stretch, Center.
- Frame rate (video): 24, 30 or 60 FPS. Lower uses less CPU and GPU. RAM barely changes.
- Wallpaper quality: High, Medium, Low. The wallpaper is drawn at full, half or quarter of the screen size. Lower uses a bit less RAM and GPU and looks softer.

Engine
- Quit wallpaper engine.

Choices are saved in `%APPDATA%\RustyWallpaper\state.json` and apply right away.

## Diagnostics

The Diagnostics page updates every second:

- Engine RAM now (private working set) and the peak since the engine started.
- Engine CPU (share of all cores).
- Actual FPS and the chosen cap.
- State (playing, paused, still image, idle) and why (fullscreen app, battery, or maximized window).
- Wallpaper file and video size (original and decoded).
- Copy report: copies all of it as text, handy for bug reports.

The engine log is `%LOCALAPPDATA%\RustyWallpaper\engine.log`.

## Tips for low RAM

- Use a 1080p video. 4K video costs more RAM because it is decoded at full size.
- Set Quality to Medium and FPS to 24 or 30.

## Honest notes

- Windows only. Needs Windows 10 or 11 with Direct3D 11.
- The engine memory numbers depend on your GPU, driver and video. Treat the 50 MB goal as a target, not a promise.
- GPU usage is not shown in Diagnostics.
- HDR video is shown without tone mapping.
- Multi-monitor and unusual codecs have had little testing.
- The battery and maximized-window pauses have had little testing on real hardware.
- Environment switches for experiments: `RUSTY_WARP`, `RUSTY_SWAP`, `RUSTY_FPS`, `RUSTY_DOWNSCALE`, `RUSTY_LOOP`.

## Project layout

- `rusty_engine/`: engine code (tray, video, system helpers). It is compiled into `rusty_wallpaper.exe`.
- `rusty_gui/`: builds `rusty_wallpaper.exe`. Slint GUI (`ui/` has the screens and the theme).
- `assets/`: the app logo (`rusty-wallpaper-logo-1024.png`), the Windows icon (`rusty-wallpaper.ico`), a 256 px window icon, and `icon_res.rs` (build helper). The build embeds the .ico as the exe icon and the tray icon, so you do not need an icon tool.
- `docs/changelog/`: notes from each development step.

## License

GNU General Public License, version 3 or (at your option) any later version (GPL-3.0-or-later). See `LICENSE`.

Copyright (C) 2026 Kareem Ahmed. This program is free software: you can redistribute it and/or modify it under the terms of the GPL. It comes with ABSOLUTELY NO WARRANTY.
