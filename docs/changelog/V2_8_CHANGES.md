Rusty Wallpaper v2.8

Changes
- rusty_engine.exe is now a Windows GUI-subsystem program. No console window opens when you double-click it, when the GUI starts it, or at Windows startup.
- If you run it from a terminal, it attaches to that terminal, so --verbose and --quit output still print there.
- The GUI starts the engine with CREATE_NO_WINDOW.
- rusty_gui.exe is also marked as a GUI-subsystem program, so it never shows a console.
- Start with Windows: the registry entry is the quoted full path of rusty_engine.exe in HKCU\...\Run. It now starts silently. If you turned it on in v2.7, the old entry still points to the same exe, so no change is needed. Toggle it off and on once if you moved the folder.

Test
1. Quit the old engine from the tray. Double-click rusty_engine.exe: tray icon only, no black window.
2. Open rusty_gui.exe, set a wallpaper, toggle Start with Windows, sign out and in: no console window.
3. From cmd: rusty_engine.exe --verbose should print in that terminal.

Windows only. Built for Windows and tested on Windows by the author.
