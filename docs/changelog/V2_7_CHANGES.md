Rusty Wallpaper v2.7

Changes
- Tray menu now has only: Open, Clear wallpaper, Quit. Start with Windows and Pause video are only in Settings.
- The v2.6 error "unknown command: set_options" came from an old engine (v2.5) still running. set_options is in the v2.6 engine.
- The GUI now detects an old engine (it answers "unknown command"), shuts it down, starts the engine from its own folder, and retries. The new engine restores your saved wallpaper.

Test
1. Leave the old engine running. Open the new rusty_gui.exe, go to Settings, toggle both switches. It should work with no error (a short pause while the engine restarts is normal).
2. Right-click the tray icon: only Open, Clear wallpaper, Quit.

Windows only. Built for Windows and tested on Windows by the author.
