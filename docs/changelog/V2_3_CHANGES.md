# Rusty Wallpaper v2.3

What your v2.2 log showed (4K, 21 s video)
- Downscale WORKED: "video downscale 3840x2160 -> 1680x944", playback at 30 fps (150 frames per 5 s).
- But memory is still high: private working set ~90-100 MB, private bytes ~275-285 MB. So the downscaler shrinks the frames we show, not the 4K decoder itself (hardware decoder keeps a pool of full 4K reference frames, about 12 MB each). That is not something the engine can shrink.
- Spike: +30-45 MB for ~10 s after every loop restart (86 -> 119/129/135 MB), then back. So the restart (flush+seek of the same decoder) refills buffers.
- Start was 123 MB with peak 182 MB (decoder warm-up + old buffers).

Changes in v2.3 (compiled only, not run)
1. Loop restart: instead of flushing and seeking the same decoder, the engine now closes the decoder completely and opens a fresh one (last frame stays on screen meanwhile; may hitch ~0.2-0.5 s at the loop point). Goal: free the decoder's buffers at each loop. Old behaviour: set RUSTY_LOOP=seek. Check engine.log: the "video loop #N" and the "frames=... private_ws_mb" lines after it.
2. optimize_to_1080p.bat (in the build zip): makes a 1080p 30 fps H.264 copy with ffmpeg (drag the video onto it; ffmpeg via: winget install Gyan.FFmpeg). This is the fix that actually removes the 4K decoder cost. Expect roughly a third of the decoder memory.

Please test: (a) the same 4K video on v2.3, send engine.log after 3 loops; (b) the _1080p.mp4 copy, send engine.log after 3 loops.
Close the GUI after applying (saves ~90 MB).
