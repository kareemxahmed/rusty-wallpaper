# Rusty Wallpaper v2.4 (on top of v2.3; compiled only, not run on Windows)

New
1. Auto-pause: when a fullscreen app/game (or screensaver/lock/presentation mode) is in front, the video stops decoding and presenting. The last frame stays on screen (the wallpaper is never removed). When you leave the fullscreen app it resumes by itself (about 2 s delay each way, to avoid flicker on alt-tab). A normal maximized window does not pause it. If any monitor has a fullscreen app, all video wallpapers pause (not per monitor). Tray menu: "Pause video when a fullscreen app is open" (checked = on, remembered in state.json). Pausing saves CPU/GPU, not RAM (your spec says so).
2. Start with Windows: tray menu item "Start with Windows" (checked = on). It writes/removes HKCU\Software\Microsoft\Windows\CurrentVersion\Run\RustyWallpaperEngine = "<path>\rusty_engine.exe". The engine starts hidden in the tray and restores the last wallpaper. Because the desktop may not be ready right at login, it retries every 3 s for up to 1 minute (log: "restore retry ok after N tries"). If you move the exe folder, toggle the item off and on again. Existing config is untouched when off.
RAM: no change in the video path (the checks are 1 small thread polling once per second; the registry work is only on click).

How to test
- Pause: play a video wallpaper, open a fullscreen video/game (F11 in a browser also counts). In engine.log (%LOCALAPPDATA%\RustyWallpaper\engine.log) you should see "video paused (fullscreen app in front)" within ~2 s, and "video resumed" after leaving. Check CPU/GPU drops while paused. Try: a maximized Notepad/browser window must NOT pause. Alt-tab between fullscreen and desktop.
- Autostart: right-click tray icon > Start with Windows (check mark). Restart Windows; the wallpaper should come back without opening the GUI. Task Manager > Startup apps should list it (name rusty_engine). Untick to remove.
- If it pauses wrongly (e.g. a borderless window that covers the screen) or doesn't pause for a certain game, send the class/name of the app and the engine.log lines.
