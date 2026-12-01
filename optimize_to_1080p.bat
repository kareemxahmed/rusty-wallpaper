@echo off
rem Makes a 1080p H.264 copy of a video (4K video costs ~3x the RAM to decode).
rem Usage: drag your video onto this file, or: optimize_to_1080p.bat "C:\path\video.mp4"
rem Needs ffmpeg: install once with  winget install Gyan.FFmpeg  (then reopen this window).
where ffmpeg >nul 2>nul || (echo ffmpeg not found. Run: winget install Gyan.FFmpeg & pause & exit /b 1)
if "%~1"=="" (echo Drag a video onto this file. & pause & exit /b 1)
ffmpeg -y -i "%~1" -vf "scale=1920:-2:flags=lanczos,fps=30" -c:v libx264 -profile:v high -level 4.1 -pix_fmt yuv420p -crf 23 -preset medium -an "%~dpn1_1080p.mp4"
echo Done: %~dpn1_1080p.mp4
pause
