# Rusty Wallpaper v2.5 (colour fix; on top of v2.4; compiled only, not run on Windows)

Problem: video wallpaper looked washed out / faded.
Likely cause: the video processor was never told the colour format of the video, so the driver guessed. Normal video is "limited range" (16-235). If it is treated as full range (0-255) the picture looks grey and faded. Matrix (BT.601 vs BT.709) mismatches shift colours slightly.

Change
- video.rs now reads the file's range / matrix / primaries (Media Foundation attributes) and tells the D3D11 video processor explicitly: source colour space (BT.709 limited by default for HD, BT.601 for SD, full range only if the file says so) and output = full-range sRGB (BT.709 primaries). The swap chain colour space is set to full-range sRGB too.
- engine.log gets one line per video: "video colour: file range=.. matrix=.. primaries=.. -> BT.709 limited (applied=true)".
- HDR / BT.2020 files: tagged as BT.2020 but NOT tone-mapped, so HDR videos can still look dull. Use an SDR (BT.709) version of the file.
- Still images: not changed. They are copied as plain sRGB BGRA with no YUV conversion, so this washed-out cause does not apply. (Images with an embedded wide-gamut ICC profile are not colour-managed; tell me if a still looks off.)

What to compare
1. Same video as wallpaper in v2.4 vs v2.5: blacks should be deeper, colours more saturated.
2. Open the same file in a player (VLC / Windows Media Player / browser) next to it; they should match.
3. Send the "video colour:" line from engine.log. If the range or matrix shows 0 / unknown and it still looks wrong, send it and a screenshot of both.
