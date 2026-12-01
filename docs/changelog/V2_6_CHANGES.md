# Rusty Wallpaper v2.6 (settings switches; on top of v2.5; compiled only, not run on Windows)

New: Settings page in the GUI (left sidebar > Settings) with two switches:
- Start with Windows
- Pause video when a fullscreen app is open
Both are controlled by the engine (registry Run value + state.json), so the tray menu and the GUI always agree. The page re-reads the engine state every time you open it. If the engine isn't running the GUI starts it. If a change fails the switch flips back and a short message shows under the switches.
Engine: new pipe commands get_options / set_options (start_with_windows, auto_pause). Tray menu unchanged.
RAM: engine unchanged. GUI got one more screen (tiny).

How to test
1. Open the GUI > Settings. Switch "Start with Windows" on, then right-click the engine tray icon: the item should show a check mark. Untick it in the tray, then reopen Settings: the switch should be off.
2. Switch "Pause video..." off, play a video, open a fullscreen app: it must keep playing (engine.log has no "video paused"). On again: pauses.
3. Restart Windows with the switch on: wallpaper returns without opening the GUI.
Not verified: the visual look of the switches (I can't see the window), so tell me if they look wrong or overlap.
