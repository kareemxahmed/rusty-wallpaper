# Rusty Wallpaper v2.2

Cause found: your test video is 3840x2160 (4K). Decoding 4K keeps 4K frames in memory (about 12 MB each, several at a time) even on a 1080p screen. Your spec also says 4K is unstable (76-120 MB). A 1080p copy of the video uses far less.

What changed (all compiled only, not run on Windows)
1. Video downscale: when the video is bigger than the screen surface, the engine asks Media Foundation for a smaller output (fits inside the swap chain size, same aspect). Logged as "video downscale 3840x2160 -> WxH". If Windows refuses, it falls back to the native size and logs "refused". RUSTY_DOWNSCALE=0 turns it off. Resolution is read from the video itself (MF_MT_FRAME_SIZE) and the screen size from the swap chain, which equals the monitor size.
   Risk: the scaler may move work to the CPU or not shrink the decoder's own buffers; I can't tell without running it. Converting the file to 1080p first is still the surest fix (ffmpeg -i in.mp4 -vf scale=1920:-2 -c:v libx264 -crf 23 -an out.mp4).
2. D3D Flush every 20 frames so dropped per-frame views are reclaimed (possible cause of the sawtooth growth).
3. Gentler loop: Flush, short pause, seek to start, Flush (your 21 s loop restart was a suspected spike).
4. Still images: header-only validation instead of a full decode, and the full-size decode is freed before the copy buffer is allocated (lower peak when changing a still).
5. Log: %LOCALAPPDATA%\RustyWallpaper\engine.log now gets a line every 5 s while video plays: frames, loops, private working set, private bytes, peak working set; plus a line at each loop restart and at start. 

Please send: engine.log (or the lines) after playing the 4K video for 2+ loops, and the same with RUSTY_DOWNSCALE=0 (cmd: set RUSTY_DOWNSCALE=0 then start rusty_engine.exe, after quitting the engine from the tray). Also try the 1080p copy of the video.
Close the GUI after applying (saves ~90 MB, wallpaper stays).
