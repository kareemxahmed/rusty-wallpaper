// E2: video wallpaper. Media Foundation source reader -> (DXVA) decoded NV12
// frame -> D3D11 video processor -> swap chain backbuffer. No CPU copies on
// the hardware path. Runs on one worker thread per monitor.
//
// RAM rules taken from the Engine Spec:
//  * the video-processor INPUT VIEW is dropped after every Blt (keeping it
//    leaks 100-145 MB);
//  * frame rate capped (default 30 fps);
//  * the decoder is never released for RAM reasons;
//  * errors keep the last frame on screen.

use super::{dest_rect, engine_log, Gpu, Scaling};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_TYPE,
    DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P601, DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709,
    DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P2020, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601,
    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P2020,
    DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain3;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;

pub struct VideoHandle {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

static VIDEOS: Mutex<Vec<VideoHandle>> = Mutex::new(Vec::new());

struct SendBox<T>(T);
unsafe impl<T> Send for SendBox<T> {}

/// Stop and join every video worker. Must run before surfaces/GPU are destroyed.
pub fn stop_all() {
    let handles: Vec<VideoHandle> = std::mem::take(&mut *VIDEOS.lock().unwrap());
    for h in &handles {
        h.stop.store(true, Ordering::Relaxed);
    }
    for mut h in handles {
        if let Some(t) = h.thread.take() {
            let _ = t.join();
        }
    }
    use std::sync::atomic::Ordering::Relaxed;
    super::system::FPS_X10.store(0, Relaxed);
    super::system::SRC_W.store(0, Relaxed);
    super::system::SRC_H.store(0, Relaxed);
    super::system::DEC_W.store(0, Relaxed);
    super::system::DEC_H.store(0, Relaxed);
}

pub fn is_video_ext(ext: &str) -> bool {
    matches!(
        ext,
        "mp4" | "m4v" | "mov" | "mkv" | "webm" | "avi" | "wmv" | "asf" | "3gp" | "mpg" | "mpeg" | "ts" | "m2ts"
    )
}

/// Start one worker for this monitor. Returns Ok once the first frame has been
/// presented, or Err((code, message)) so the GUI can say why it is unsupported.
pub fn start(
    gpu: &Gpu,
    path: &std::path::Path,
    scaling: Scaling,
    fps_cap: u32,
) -> Result<(), (String, String)> {
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<Result<(), (String, String)>>();
    let gpu_box = SendBox(Gpu {
        device: gpu.device.clone(),
        context: gpu.context.clone(),
        swap: gpu.swap.clone(),
        upload: std::cell::RefCell::new(None),
    });
    let path = path.to_path_buf();
    let stop2 = stop.clone();
    let thread = std::thread::spawn(move || {
        let gpu_box = gpu_box;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
        }
        run(&gpu_box.0, &path, scaling, fps_cap.clamp(1, 60), &stop2, tx);
        drop(gpu_box);
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    });
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(())) => {
            VIDEOS.lock().unwrap().push(VideoHandle { stop, thread: Some(thread) });
            Ok(())
        }
        Ok(Err(e)) => {
            stop.store(true, Ordering::Relaxed);
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            stop.store(true, Ordering::Relaxed);
            let _ = thread.join();
            Err(("decode_failed".into(), "timed out opening the video (no first frame in 10 s)".into()))
        }
    }
}

fn hr(e: windows::core::Error) -> String {
    format!("HRESULT=0x{:08X} {}", e.code().0, e.message())
}

struct Pipeline {
    reader: IMFSourceReader,
    vdev: ID3D11VideoDevice,
    vctx: ID3D11VideoContext,
    venum: ID3D11VideoProcessorEnumerator,
    vproc: ID3D11VideoProcessor,
    width: u32,
    height: u32,
    stride: u32,
    out_w: u32,
    out_h: u32,
    scaling: Scaling,
    sys_tex: Option<ID3D11Texture2D>,
}

fn open(gpu: &Gpu, path: &std::path::Path, scaling: Scaling) -> Result<Pipeline, (String, String)> {
    let unsupported = |m: String| ("unsupported".to_string(), m);
    unsafe {
        // The device is shared with the swap chain thread-safely.
        if let Ok(mt) = gpu.device.cast::<windows::Win32::Graphics::Direct3D11::ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }
        let mut token = 0u32;
        let mut mgr: Option<IMFDXGIDeviceManager> = None;
        MFCreateDXGIDeviceManager(&mut token, &mut mgr).map_err(|e| ("decode_failed".into(), hr(e)))?;
        let mgr = mgr.unwrap();
        mgr.ResetDevice(&gpu.device, token).map_err(|e| ("decode_failed".into(), hr(e)))?;

        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 4).map_err(|e| ("decode_failed".into(), hr(e)))?;
        let attrs = attrs.unwrap();
        attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &mgr).map_err(|e| ("decode_failed".into(), hr(e)))?;
        attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1).ok();
        // Smaller decoder queue: fewer buffered frames in RAM.
        attrs.SetUINT32(&MF_LOW_LATENCY, 1).ok();
        let downscale = std::env::var("RUSTY_DOWNSCALE").map(|v| v != "0").unwrap_or(true);
        if downscale {
            // Lets the reader insert a scaler so we can ask for a smaller output size.
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1).ok();
        }
        let wpath: Vec<u16> = path.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
        let reader = MFCreateSourceReaderFromURL(PCWSTR(wpath.as_ptr()), &attrs)
            .map_err(|e| unsupported(format!("cannot open this video on this PC ({})", hr(e))))?;
        let vstream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false).ok();
        reader.SetStreamSelection(vstream, true).map_err(|e| unsupported(format!("no video stream ({})", hr(e))))?;
        let mt = MFCreateMediaType().map_err(|e| ("decode_failed".into(), hr(e)))?;
        mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ok();
        mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).ok();
        reader
            .SetCurrentMediaType(vstream, None, &mt)
            .map_err(|e| unsupported(format!("no decoder for this video format on this PC ({})", hr(e))))?;
        let cur = reader.GetCurrentMediaType(vstream).map_err(|e| ("decode_failed".into(), hr(e)))?;
        let packed = cur.GetUINT64(&MF_MT_FRAME_SIZE).map_err(|e| ("decode_failed".into(), hr(e)))?;
        let mut width = (packed >> 32) as u32;
        let mut height = (packed & 0xffff_ffff) as u32;
        let src_w = width;
        let src_h = height;
        let mut stride = cur.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| (s as i32).unsigned_abs()).unwrap_or(width).max(width);

        let sd = gpu.swap.GetDesc1().map_err(|e| ("decode_failed".into(), hr(e)))?;
        // Source bigger than the screen surface (e.g. 4K video on a 1080p screen):
        // ask for a smaller output so every frame we hold is smaller. Falls back to
        // the native size if the scaler is refused.
        if downscale && (width > sd.Width || height > sd.Height) && sd.Width >= 320 && sd.Height >= 200 {
            let s = (sd.Width as f64 / width as f64).min(sd.Height as f64 / height as f64);
            let nw = (((width as f64 * s) as u32) & !1).max(2);
            let nh = (((height as f64 * s) as u32) & !1).max(2);
            let small = MFCreateMediaType().map_err(|e| ("decode_failed".into(), hr(e)))?;
            small.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ok();
            small.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).ok();
            small.SetUINT64(&MF_MT_FRAME_SIZE, ((nw as u64) << 32) | nh as u64).ok();
            if reader.SetCurrentMediaType(vstream, None, &small).is_ok() {
                if let Ok(t) = reader.GetCurrentMediaType(vstream) {
                    if let Ok(pk) = t.GetUINT64(&MF_MT_FRAME_SIZE) {
                        width = (pk >> 32) as u32;
                        height = (pk & 0xffff_ffff) as u32;
                        stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| (s as i32).unsigned_abs()).unwrap_or(width).max(width);
                    }
                }
                engine_log(&format!("video downscale {}x{} -> {}x{}", src_w, src_h, width, height));
            } else {
                // restore the native NV12 type
                let _ = reader.SetCurrentMediaType(vstream, None, &mt);
                engine_log(&format!("video downscale refused, using native {}x{}", src_w, src_h));
            }
        } else {
            engine_log(&format!("video source {}x{} output surface {}x{}", src_w, src_h, sd.Width, sd.Height));
        }
        let vdev: ID3D11VideoDevice = gpu.device.cast().map_err(|e| unsupported(format!("GPU has no video processor ({})", hr(e))))?;
        let vctx: ID3D11VideoContext = gpu.context.cast().map_err(|e| unsupported(format!("GPU has no video context ({})", hr(e))))?;
        let cd = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL { Numerator: 30, Denominator: 1 },
            InputWidth: width,
            InputHeight: height,
            OutputFrameRate: DXGI_RATIONAL { Numerator: 30, Denominator: 1 },
            OutputWidth: sd.Width,
            OutputHeight: sd.Height,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        let venum = vdev.CreateVideoProcessorEnumerator(&cd).map_err(|e| ("decode_failed".into(), hr(e)))?;
        let vproc = vdev.CreateVideoProcessor(&venum, 0).map_err(|e| ("decode_failed".into(), hr(e)))?;
        // Colour: tell the video processor what the source colours are and that the
        // output is full-range sRGB. Without this the driver guesses, and limited-range
        // video shown as full range looks washed out / faded.
        {
            let native = reader.GetNativeMediaType(vstream, 0).ok();
            let geti = |name: &GUID| -> u32 {
                native.as_ref().and_then(|t| t.GetUINT32(name).ok())
                    .or_else(|| cur.GetUINT32(name).ok())
                    .unwrap_or(0)
            };
            let range = geti(&MF_MT_VIDEO_NOMINAL_RANGE); // 1 = 0-255, 2 = 16-235
            let matrix = geti(&MF_MT_YUV_MATRIX); // 1 = BT.709, 2 = BT.601, 4/5 = BT.2020
            let primaries = geti(&MF_MT_VIDEO_PRIMARIES); // 9 = BT.2020
            let full = range == 1; // unknown -> assume normal limited-range video
            let bt2020 = matrix == 4 || matrix == 5 || primaries == 9;
            let bt601 = !bt2020 && (matrix == 2 || (matrix == 0 && src_w < 1280 && src_h < 720));
            let stream_cs: DXGI_COLOR_SPACE_TYPE = if bt2020 {
                if full { DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P2020 } else { DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P2020 }
            } else if bt601 {
                if full { DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P601 } else { DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601 }
            } else if full {
                DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709
            } else {
                DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709
            };
            let mut applied = false;
            if let Ok(vctx1) = vctx.cast::<ID3D11VideoContext1>() {
                vctx1.VideoProcessorSetStreamColorSpace1(&vproc, 0, stream_cs);
                vctx1.VideoProcessorSetOutputColorSpace1(&vproc, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
                applied = true;
            }
            if let Ok(sc3) = gpu.swap.cast::<IDXGISwapChain3>() {
                let _ = sc3.SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            }
            engine_log(&format!(
                "video colour: file range={} matrix={} primaries={} -> {} {} (applied={}){}",
                range, matrix, primaries,
                if bt2020 { "BT.2020" } else if bt601 { "BT.601" } else { "BT.709" },
                if full { "full" } else { "limited" },
                applied,
                if bt2020 { " (HDR not tone-mapped)" } else { "" }
            ));
        }
        // Progressive, no auto processing, no extra filters: least memory.
        vctx.VideoProcessorSetStreamAutoProcessingMode(&vproc, 0, false);
        super::system::SRC_W.store(src_w, Ordering::Relaxed);
        super::system::SRC_H.store(src_h, Ordering::Relaxed);
        super::system::DEC_W.store(width, Ordering::Relaxed);
        super::system::DEC_H.store(height, Ordering::Relaxed);
        Ok(Pipeline {
            reader, vdev, vctx, venum, vproc, width, height, stride,
            out_w: sd.Width, out_h: sd.Height, scaling, sys_tex: None,
        })
    }
}

enum Frame {
    Got(IMFSample, i64),
    End,
}

fn read(p: &Pipeline) -> Result<Frame, String> {
    unsafe {
        loop {
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut sample: Option<IMFSample> = None;
            p.reader
                .ReadSample(
                    MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut ts),
                    Some(&mut sample),
                )
                .map_err(hr)?;
            if flags & (MF_SOURCE_READERF_ERROR.0 as u32) != 0 {
                return Err("decoder error".into());
            }
            if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                return Ok(Frame::End);
            }
            if let Some(s) = sample {
                return Ok(Frame::Got(s, ts));
            }
            // stream tick / format change without a sample: read again
        }
    }
}

fn rewind(p: &Pipeline) -> Result<(), String> {
    unsafe {
        let pv = PROPVARIANT::from(0i64);
        p.reader
            .SetCurrentPosition(&GUID::zeroed(), &pv)
            .map_err(hr)
    }
}

/// Blt one decoded sample to the swap chain and present. The input view is
/// created, used and dropped inside this function (leak rule).
fn present(gpu: &Gpu, p: &mut Pipeline, sample: &IMFSample) -> Result<(), String> {
    unsafe {
        let buffer = sample.GetBufferByIndex(0).map_err(hr)?;
        let (tex, sub): (ID3D11Texture2D, u32) = match buffer.cast::<IMFDXGIBuffer>() {
            Ok(dxgi) => {
                let mut raw: *mut std::ffi::c_void = std::ptr::null_mut();
                dxgi.GetResource(&ID3D11Texture2D::IID, &mut raw).map_err(hr)?;
                let t = ID3D11Texture2D::from_raw(raw);
                (t, dxgi.GetSubresourceIndex().unwrap_or(0))
            }
            Err(_) => {
                // Software decoder: copy the NV12 frame into one reusable texture.
                if p.sys_tex.is_none() {
                    let desc = D3D11_TEXTURE2D_DESC {
                        Width: p.width,
                        Height: p.height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_NV12,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                        ..Default::default()
                    };
                    let mut t = None;
                    gpu.device.CreateTexture2D(&desc, None, Some(&mut t)).map_err(hr)?;
                    p.sys_tex = t;
                }
                let t = p.sys_tex.clone().unwrap();
                let contig = sample.ConvertToContiguousBuffer().map_err(hr)?;
                let mut data: *mut u8 = std::ptr::null_mut();
                let mut maxlen = 0u32;
                let mut curlen = 0u32;
                contig.Lock(&mut data, Some(&mut maxlen), Some(&mut curlen)).map_err(hr)?;
                gpu.context.UpdateSubresource(&t, 0, None, data as *const _, p.stride, 0);
                let _ = contig.Unlock();
                (t, 0)
            }
        };

        let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: sub },
            },
        };
        let mut in_view = None;
        p.vdev.CreateVideoProcessorInputView(&tex, &p.venum, &in_desc, Some(&mut in_view)).map_err(hr)?;
        let backbuffer: ID3D11Texture2D = gpu.swap.GetBuffer(0).map_err(hr)?;
        let out_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
            },
        };
        let mut out_view = None;
        p.vdev.CreateVideoProcessorOutputView(&backbuffer, &p.venum, &out_desc, Some(&mut out_view)).map_err(hr)?;

        // Scaling: compute destination like the still-image path, clip it to
        // the swap chain and crop the source by the same proportion.
        let (ow, oh) = (p.out_w as i32, p.out_h as i32);
        let (iw, ih) = (p.width as i32, p.height as i32);
        let (dx, dy, dw, dh) = dest_rect(p.scaling, ow, oh, iw, ih);
        let cx0 = dx.max(0);
        let cy0 = dy.max(0);
        let cx1 = (dx + dw).min(ow);
        let cy1 = (dy + dh).min(oh);
        let sx0 = ((cx0 - dx) as f64 * iw as f64 / dw as f64).round() as i32;
        let sy0 = ((cy0 - dy) as f64 * ih as f64 / dh as f64).round() as i32;
        let sx1 = ((cx1 - dx) as f64 * iw as f64 / dw as f64).round() as i32;
        let sy1 = ((cy1 - dy) as f64 * ih as f64 / dh as f64).round() as i32;
        let src = RECT { left: sx0, top: sy0, right: sx1.max(sx0 + 1), bottom: sy1.max(sy0 + 1) };
        let dst = RECT { left: cx0, top: cy0, right: cx1.max(cx0 + 1), bottom: cy1.max(cy0 + 1) };
        let full = RECT { left: 0, top: 0, right: ow, bottom: oh };
        p.vctx.VideoProcessorSetStreamSourceRect(&p.vproc, 0, true, Some(&src));
        p.vctx.VideoProcessorSetStreamDestRect(&p.vproc, 0, true, Some(&dst));
        p.vctx.VideoProcessorSetOutputTargetRect(&p.vproc, true, Some(&full));

        let stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: std::mem::ManuallyDrop::new(in_view),
            ..Default::default()
        };
        let streams = [stream];
        let blt = p.vctx.VideoProcessorBlt(&p.vproc, out_view.as_ref().unwrap(), 0, &streams);
        // Leak rule: release the input view right after the Blt.
        let mut streams = streams;
        std::mem::ManuallyDrop::drop(&mut streams[0].pInputSurface);
        drop(out_view);
        drop(backbuffer);
        drop(tex);
        blt.map_err(hr)?;
        let pres = gpu.swap.Present(1, Default::default());
        if pres.is_err() {
            return Err(format!("Present HRESULT=0x{:08X}", pres.0));
        }
        Ok(())
    }
}

fn run(
    gpu: &Gpu,
    path: &std::path::Path,
    scaling: Scaling,
    fps_cap: u32,
    stop: &AtomicBool,
    tx: mpsc::Sender<Result<(), (String, String)>>,
) {
    let mut p = match open(gpu, path, scaling) {
        Ok(p) => p,
        Err(e) => {
            let _ = tx.send(Err(e));
            return;
        }
    };
    // First frame decides "supported on this PC".
    let (first, first_ts) = match read(&p) {
        Ok(Frame::Got(s, ts)) => (s, ts),
        Ok(Frame::End) => {
            let _ = tx.send(Err(("decode_failed".into(), "video has no frames".into())));
            return;
        }
        Err(e) => {
            let _ = tx.send(Err(("unsupported".into(), format!("cannot decode the first frame on this PC ({})", e))));
            return;
        }
    };
    if let Err(e) = present(gpu, &mut p, &first) {
        let _ = tx.send(Err(("decode_failed".into(), e)));
        return;
    }
    drop(first);
    let _ = tx.send(Ok(()));
    engine_log(&format!("video playing {}x{} cap={}fps", p.width, p.height, fps_cap));

    let min_gap: i64 = 10_000_000 / fps_cap as i64; // 100 ns units
    let mut clock = Instant::now();
    let mut base_ts = first_ts; // timeline origin of the current loop pass
    let mut offset: i64 = 0; // accumulated length of finished passes
    let mut last_shown_ts = first_ts;
    let mut last_ts = first_ts;
    let mut frames: u64 = 0;
    let mut loops: u32 = 0;
    let mut last_log = Instant::now();
    let mut fps_t = Instant::now();
    let mut fps_n: u64 = 0;
    engine_log(&format!("video start {}", super::mem_line()));
    while !stop.load(Ordering::Relaxed) {
        // Auto-pause: no decoding or presenting while a fullscreen app is in front.
        // The last frame stays on screen; on resume the clock skips the paused time.
        if super::system::VIDEO_PAUSED.load(Ordering::Relaxed) {
            let paused_at = Instant::now();
            while super::system::VIDEO_PAUSED.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
            }
            clock += paused_at.elapsed();
            continue;
        }
        match read(&p) {
            Ok(Frame::Got(s, ts)) => {
                last_ts = ts;
                if ts - last_shown_ts < min_gap && ts >= last_shown_ts {
                    continue; // over the fps cap: drop this frame
                }
                let due = (ts - base_ts + offset).max(0) as u64 * 100; // ns since clock start
                let now = clock.elapsed().as_nanos() as u64;
                if due > now {
                    let mut wait = Duration::from_nanos(due - now);
                    while wait > Duration::ZERO && !stop.load(Ordering::Relaxed) {
                        let step = wait.min(Duration::from_millis(50));
                        std::thread::sleep(step);
                        wait -= step;
                    }
                } else if now - due > 250_000_000 {
                    // far behind (PC was busy): resync instead of racing
                    clock = Instant::now() - Duration::from_nanos(due);
                }
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                if let Err(e) = present(gpu, &mut p, &s) {
                    engine_log(&format!("video present failed, keeping last frame: {}", e));
                    break;
                }
                last_shown_ts = ts;
                frames += 1;
                fps_n += 1;
                if fps_t.elapsed() >= Duration::from_secs(2) {
                    let f = fps_n as f64 / fps_t.elapsed().as_secs_f64();
                    super::system::FPS_X10.store((f * 10.0) as u32, Ordering::Relaxed);
                    fps_t = Instant::now();
                    fps_n = 0;
                }
                // Let the driver reclaim the per-frame views we dropped.
                if frames % 20 == 0 {
                    unsafe { gpu.context.Flush() };
                }
                if last_log.elapsed() >= Duration::from_secs(5) {
                    last_log = Instant::now();
                    engine_log(&format!("video frames={} loops={} {}", frames, loops, super::mem_line()));
                }
            }
            Ok(Frame::End) => {
                loops += 1;
                engine_log(&format!("video loop #{} {}", loops, super::mem_line()));
                offset += (last_ts - base_ts).max(0) + min_gap;
                base_ts = 0;
                last_shown_ts = i64::MIN / 2;
                unsafe { gpu.context.Flush() };
                std::thread::sleep(Duration::from_millis(30));
                if std::env::var("RUSTY_LOOP").map(|v| v == "seek").unwrap_or(false) {
                    // v2.2 behaviour: flush + seek on the same decoder.
                    if let Err(e) = rewind(&p) {
                        engine_log(&format!("video loop failed, keeping last frame: {}", e));
                        break;
                    }
                } else {
                    // v2.3: throw the whole decoder away and open a fresh one, so the
                    // decoder's buffers are freed instead of being flushed and refilled.
                    let (path_c, scaling_c) = (path.to_path_buf(), p.scaling);
                    drop(p);
                    unsafe { gpu.context.ClearState(); gpu.context.Flush() };
                    match open(gpu, &path_c, scaling_c) {
                        Ok(np) => p = np,
                        Err(e) => {
                            engine_log(&format!("video reopen failed, keeping last frame: {} {}", e.0, e.1));
                            return;
                        }
                    }
                }
                unsafe { gpu.context.Flush() };
            }
            Err(e) => {
                engine_log(&format!("video read failed, keeping last frame: {}", e));
                break;
            }
        }
    }
    unsafe {
        gpu.context.ClearState();
        gpu.context.Flush();
    }
}
