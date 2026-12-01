# Rusty Wallpaper v2.1 (RAM fix)

Why v2 used 77 MB (still) / 107 MB (video): in v2 I turned WARP off for everything. Your own logs in engine_verify show the opposite: WARP engine = ~6 MB private WS (7 MB private bytes), real GPU = 13-20 MB WS (55-69 MB private bytes) because the GPU driver loads its own memory into the process. So v2 made stills worse.

Changes
1. Still images: back to WARP (software D3D), no video components loaded. Expected: far below 77 MB (your logs: ~6-7 MB for the engine itself; the real number on your PC needs measuring).
2. Video: real GPU is required for hardware decode, so the driver cost stays. Added MF_LOW_LATENCY (smaller decoder queue). Video device and video components are created only when a video is applied. Honest expectation: 107 -> somewhat lower, I can't promise 60 until measured. Your spec measured 38-45 MB for the spike.
3. Experiment switches (no rebuild; set before starting the engine, e.g. in cmd: set RUSTY_SWAP=1 && rusty_engine.exe):
   RUSTY_SWAP=1 (half-size swap chain, GPU stretches, a bit softer), RUSTY_SWAP=0 (tiny), RUSTY_FPS=24 (lower fps cap for video), RUSTY_WARP=0 (hardware GPU for stills).
4. rusty_gui.exe is unchanged (92 MB is the GUI itself, Slint UI). The engine keeps the wallpaper when the GUI is closed, so close the GUI after applying: that saves the 92 MB. (Closing the GUI only exits the GUI.)

Please measure (Task Manager > Details > rusty_engine.exe > "Memory (active private working set)", not the Processes tab sum):
 a) still image after 1 min  b) video after 30 s and after 3 min (must stay flat)  c) same video with RUSTY_SWAP=1 and with RUSTY_FPS=24.
 Send the three numbers + monitor resolution + video resolution/codec.
Do not use working-set trimming to make the number look smaller (your spec says not to; it only hides memory).
Windows only. Built for Windows and tested on Windows by the author.
