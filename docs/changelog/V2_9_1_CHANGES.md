Rusty Wallpaper v2.9.1

Fix in 2.9.1
- In v2.9 the frame rate and quality buttons did nothing if an older v2.8 engine was still running: it accepted the command but ignored it, so the buttons jumped back. The GUI now checks that the engine reports fps and quality. If not, it shuts the old engine down and starts the new one next to it.

New in Settings (from 2.9)
- Frame rate (video): 24 / 30 / 60 FPS. Lower = less CPU/GPU and power. RAM barely changes. Default 30.
- Wallpaper quality: High / Medium / Low. This is the size the wallpaper is drawn at: full, half, quarter of the screen. Lower = a bit less RAM and GPU, softer picture. Default High. Applies to images and video.
- Both apply right away (the current wallpaper is reloaded, so you may see a short blink) and are saved. The engine restores them at login.
- If an old engine is still running, the GUI replaces it automatically (as in v2.7).
- The RUSTY_FPS and RUSTY_SWAP environment switches still override the saved values.

Test
1. Set a video wallpaper. Open Settings, pick 24, then 60 FPS. Check engine.log for "fps -> ...".
2. Pick Medium, then Low. Picture gets softer. Check RAM in Task Manager (Details, private working set).
3. Quit and start the engine again: the choices should stay.

Windows only. Built for Windows and tested on Windows by the author. RAM savings from Medium/Low are not measured. I did not check how the new rows look on screen.
