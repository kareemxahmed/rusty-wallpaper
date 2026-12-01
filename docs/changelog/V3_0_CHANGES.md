Rusty Wallpaper v3.0

New: Diagnostics page (sidebar > Diagnostics). Updates every second while open.
- Engine RAM now (private working set, the Task Manager Details number) and the peak since the engine started. The number turns blue when the peak is 60 MB or less.
- Engine CPU in % of all cores.
- Actual FPS (measured, not the cap) and the cap you chose.
- State: Playing video / Paused / Still image / Idle, with the reason. Paused means a fullscreen app is in front.
- Wallpaper file name and video size (original size and the size it is decoded at).
- "Copy report" copies all of it as plain text to the clipboard. Paste it to send me.
- GPU use is not measured. The page says so.

Fix: the GUI now replaces ANY older engine that does not report the new fields (this was the v2.8 engine ignoring the frame rate and quality buttons). Diagnostics does the same.

Test
1. Open the GUI, go to Diagnostics. Set a video wallpaper and watch RAM, CPU and FPS.
2. Open a fullscreen app or game: state should change to Paused after about 2 s.
3. Click Copy report and paste it in Notepad.

Windows only. Built for Windows and tested on Windows by the author. The page layout was not viewed on screen. RAM peak is sampled once per second.
