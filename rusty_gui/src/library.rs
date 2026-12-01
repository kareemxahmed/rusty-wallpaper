use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use windows::core::{w, GUID, PCWSTR};
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Graphics::Imaging::{
    IWICImagingFactory, CLSID_WICImagingFactory, GUID_ContainerFormatPng,
    GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone,
    WICBitmapEncoderNoCache, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnLoad, WICRect,
};
use windows::Win32::Media::MediaFoundation::{
    MFCreateAttributes, MFCreateMediaType, MFCreateSourceReaderFromURL, MFShutdown, MFStartup,
    MFMediaType_Video, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_PD_DURATION,
    MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READER_MEDIASOURCE, MF_SOURCE_READERF_ENDOFSTREAM, MFSTARTUP_FULL, MF_VERSION,
    MFVideoFormat_RGB32,
};
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Variant::VT_I8;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    IFileOpenDialog, SIGDN_FILESYSPATH, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETDESKWALLPAPER,
    SystemParametersInfoW, SYSTEM_PARAMETERS_INFO_ACTION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

pub const THUMB_WIDTH: u32 = 480;
pub const THUMB_HEIGHT: u32 = 300;

// CLSID_FileOpenDialog = {DC1C5A9C-E88A-4DDE-A5A1-60F82A20AEF7}
const CLSID_FILE_OPEN_DIALOG: GUID = GUID::from_u128(0xdc1c5a9c_e88a_4dde_a5a1_60f82a20aef7);

#[derive(Clone, Serialize, Deserialize)]
pub struct LibraryItem {
    pub id: i64,
    pub path: String,
    pub title: String,
    pub kind: String,
    pub caption: String,
    pub thumb: String,
    pub added: u64,
    pub missing: bool,
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct LibraryState {
    pub items: Vec<LibraryItem>,
    pub active_id: i64,
}

pub struct ThumbResult {
    pub id: i64,
    pub caption: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub struct ComGuard {
    initialized: bool,
}

impl ComGuard {
    pub fn new() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            initialized: hr.is_ok(),
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { CoUninitialize() };
        }
    }
}

fn app_dir(env_name: &str) -> PathBuf {
    let base = std::env::var(env_name).unwrap_or_else(|_| "C:\\Users\\PC\\AppData\\Roaming".into());
    PathBuf::from(base).join("RustyWallpaper")
}

pub fn library_path() -> PathBuf {
    app_dir("APPDATA").join("library.json")
}

/// Versioned thumbnail cache. The old `thumbs` folder held PNGs written with
/// swapped R/B (the WIC PNG encoder coerces 32bppRGBA to 32bppBGRA), so it is
/// left untouched and every thumbnail regenerates here instead.
pub fn thumb_dir() -> PathBuf {
    app_dir("LOCALAPPDATA").join("thumbs-v2")
}

pub fn reset() {
    let _ = std::fs::remove_file(library_path());
    let _ = std::fs::remove_dir_all(thumb_dir());
}

pub fn load() -> LibraryState {
    let path = library_path();
    let mut state = match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
        Err(_) => LibraryState::default(),
    };
    for item in &mut state.items {
        item.missing = !Path::new(&item.path).exists();
        // library.json still stores paths into the old `thumbs` folder. Move
        // every item to the versioned folder in memory so old, wrong-colour
        // PNGs are never loaded; save() persists the new paths on first run.
        let versioned = thumb_dir()
            .join(format!("{}.png", item.id))
            .to_string_lossy()
            .to_string();
        item.thumb = versioned;
    }
    state
}

pub fn save(state: &LibraryState) {
    let path = library_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(state) {
        let _ = std::fs::write(path, text);
    }
}

pub const MAX_TITLE_LEN: usize = 80;

/// Rename an item in the in-memory library state. Trims the new title,
/// rejects empty/whitespace-only input, and caps it at `MAX_TITLE_LEN`
/// characters. Touches library data only: the wallpaper file on disk is
/// never renamed, moved or deleted. Returns the stored title on success.
pub fn rename(state: &mut LibraryState, id: i64, new_title: &str) -> Result<String, String> {
    let trimmed = new_title.trim();
    if trimmed.is_empty() {
        return Err("name cannot be empty".to_string());
    }
    let title: String = trimmed.chars().take(MAX_TITLE_LEN).collect();
    let item = state
        .items
        .iter_mut()
        .find(|item| item.id == id)
        .ok_or_else(|| format!("library item {} not found", id))?;
    item.title = title.clone();
    Ok(title)
}

/// Remove an item from the in-memory library state and delete its cached
/// thumbnail. The source wallpaper file is never touched. If the removed
/// item was active, `active_id` is cleared so no card stays selected.
pub fn remove(state: &mut LibraryState, id: i64) -> Result<(), String> {
    let index = state
        .items
        .iter()
        .position(|item| item.id == id)
        .ok_or_else(|| format!("library item {} not found", id))?;
    let item = state.items.remove(index);
    if Path::new(&item.thumb).exists() {
        std::fs::remove_file(&item.thumb)
            .map_err(|error| format!("remove thumbnail {}: {}", item.thumb, error))?;
    }
    if state.active_id == id {
        state.active_id = 0;
    }
    Ok(())
}

pub fn stable_id(path: &str) -> i64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.to_lowercase().as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    // Slint `int` is i32; keep ids positive and representable on both sides.
    // The mask MUST match the inline hash in main.rs or the same file path
    // hashes to two different ids and the freshly-added wallpaper never gets
    // decoded.
    (hash & 0x7fff_ffff) as i64
}

/// Canonical form used as the hashing input: absolute path with the Win32
/// `\\?\` long-path prefix stripped, lowercased. Media Foundation rejects the
/// prefix; WIC accepts both. Keeping this in one place guarantees add_paths()
/// and main.rs's add-dialog path agree.
pub fn canonical_path(path: &Path) -> Option<String> {
    let absolute = std::fs::canonicalize(path).ok()?;
    let raw = absolute.to_string_lossy().to_string();
    let text = raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_string();
    Some(text)
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_lowercase()
}

fn kind_of(path: &Path) -> &'static str {
    match extension(path).as_str() {
        "mp4" | "m4v" | "mov" | "mkv" | "webm" | "avi" | "wmv" | "asf" | "3gp" | "mpg" | "mpeg" | "ts" | "m2ts" => "Video",
        // GIF is treated as a still wallpaper: SystemParametersInfoW only
        // applies the first frame, so it lives as an Image kind in the model
        // and decodes through WIC like PNG/JPG. (Animated wallpaper needs the
        // engine; this keeps the click honest — see set_desktop_wallpaper.)
        "gif" => "Gif",
        _ => "Image",
    }
}

fn wide(path: &Path) -> Vec<u16> {
    use std::iter::once;
    path.to_string_lossy().encode_utf16().chain(once(0)).collect()
}

pub fn add_paths(state: &mut LibraryState, paths: &[PathBuf]) {
    let _com = ComGuard::new();
    for path in paths {
        let text = match canonical_path(path) {
            Some(value) => value,
            None => continue,
        };
        let id = stable_id(&text);
        if state.items.iter().any(|item| item.id == id) {
            continue;
        }
        let absolute = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let title = absolute
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("wallpaper")
            .to_string();
        let ext = extension(&absolute);
        let kind = kind_of(&absolute).to_string();
        let caption = format!("{} \u{00b7} preparing", ext.to_uppercase());
        let thumb = thumb_dir().join(format!("{}.png", id));
        state.items.push(LibraryItem {
            id,
            path: text,
            title,
            kind,
            caption,
            thumb: thumb.to_string_lossy().to_string(),
            added: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            missing: false,
        });
    }
    save(state);
}

pub fn open_file_dialog() -> Vec<PathBuf> {
    let mut result = Vec::new();
    let _com = ComGuard::new();
    unsafe {
        let dialog: IFileOpenDialog =
            match CoCreateInstance(&CLSID_FILE_OPEN_DIALOG, None, CLSCTX_INPROC_SERVER) {
                Ok(value) => value,
                Err(error) => {
                    eprintln!("file dialog: HRESULT 0x{:08X} ({})", error.code().0, error);
                    return result;
                }
            };
        let names = [
            w!("Images (png, jpg, jpeg, webp, gif)").to_owned(),
            w!("Videos (mp4, mkv, webm, mov, avi, wmv...)").to_owned(),
            w!("All supported").to_owned(),
        ];
        let specs = [
            w!("*.png;*.jpg;*.jpeg;*.webp;*.gif").to_owned(),
            w!("*.mp4;*.m4v;*.mov;*.mkv;*.webm;*.avi;*.wmv;*.asf;*.3gp;*.mpg;*.mpeg;*.ts;*.m2ts").to_owned(),
            w!("*.png;*.jpg;*.jpeg;*.webp;*.gif;*.mp4;*.m4v;*.mov;*.mkv;*.webm;*.avi;*.wmv;*.asf;*.3gp;*.mpg;*.mpeg;*.ts;*.m2ts").to_owned(),
        ];
        let filters = [
            COMDLG_FILTERSPEC {
                pszName: PCWSTR(names[0].as_ptr()),
                pszSpec: PCWSTR(specs[0].as_ptr()),
            },
            COMDLG_FILTERSPEC {
                pszName: PCWSTR(names[1].as_ptr()),
                pszSpec: PCWSTR(specs[1].as_ptr()),
            },
            COMDLG_FILTERSPEC {
                pszName: PCWSTR(names[2].as_ptr()),
                pszSpec: PCWSTR(specs[2].as_ptr()),
            },
        ];
        let _ = dialog.SetFileTypes(&filters);
        let _ = dialog.SetTitle(w!("Add wallpaper"));
        let _ = dialog.SetOptions(FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST);
        let hwnd = GetForegroundWindow();
        if dialog.Show(Some(hwnd)).is_err() {
            return result;
        }
        if let Ok(items) = dialog.GetResults() {
            if let Ok(count) = items.GetCount() {
                for index in 0..count {
                    if let Ok(item) = items.GetItemAt(index) {
                        if let Ok(name) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                            let text = name.to_string().unwrap_or_default();
                            if !text.is_empty() {
                                result.push(PathBuf::from(text));
                            }
                        }
                    }
                }
            }
        }
    }
    result
}

fn factory() -> windows::core::Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn cover_crop(source_width: u32, source_height: u32) -> (u32, u32) {
    // Cover the THUMB_WIDTH × THUMB_HEIGHT box. The scaler output must be at
    // least THUMB_WIDTH × THUMB_HEIGHT on both axes, otherwise the centre crop
    // below runs out of rows/columns and WIC rejects CopyPixels with
    // 0x80070057 (E_INVALIDARG) — that was the cause of every PNG/JPG
    // thumbnail failing.
    let target = THUMB_WIDTH as f32 / THUMB_HEIGHT as f32;
    let source = source_width as f32 / source_height as f32;
    if source > target {
        // Source is wider than target: scale by height, width overflows.
        (
            ((THUMB_HEIGHT as f32 * source_width as f32 / source_height as f32).round() as u32)
                .max(THUMB_WIDTH),
            THUMB_HEIGHT,
        )
    } else {
        // Source is taller than target: scale by width, height overflows.
        (
            THUMB_WIDTH,
            ((THUMB_WIDTH as f32 * source_height as f32 / source_width as f32).round() as u32)
                .max(THUMB_HEIGHT),
        )
    }
}

fn crop_rect(scaled_width: u32, scaled_height: u32) -> WICRect {
    WICRect {
        X: (scaled_width.saturating_sub(THUMB_WIDTH) / 2) as i32,
        Y: (scaled_height.saturating_sub(THUMB_HEIGHT) / 2) as i32,
        Width: THUMB_WIDTH as i32,
        Height: THUMB_HEIGHT as i32,
    }
}

/// Encode an RGBA buffer to a PNG at the given size. Used both for the
/// library thumbnail cache (THUMB_WIDTH × THUMB_HEIGHT) and for the video
/// poster PNG written next to a video so its first frame can be applied as
/// the desktop wallpaper.
fn save_rgba_png(
    factory: &IWICImagingFactory,
    path: &Path,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> windows::core::Result<()> {
    let wide_path = wide(path);
    unsafe {
        let stream = factory.CreateStream()?;
        stream.InitializeFromFilename(PCWSTR::from_raw(wide_path.as_ptr()), GENERIC_WRITE.0)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, &GUID::zeroed())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        let mut options = None;
        encoder.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.ok_or_else(|| {
            windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
        })?;
        let options = options.ok_or_else(|| {
            windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
        })?;
        frame.Initialize(&options)?;
        frame.SetSize(width, height)?;
        // ROOT CAUSE of swapped thumbnails: the WIC PNG encoder does not
        // accept 32bppRGBA. SetPixelFormat(&GUID_WICPixelFormat32bppRGBA)
        // returns S_OK but silently changes the format to 32bppBGRA, so our
        // RGBA bytes were written as if they were BGRA (R and B swapped).
        // Ask for BGRA explicitly and swizzle the non-premultiplied RGBA
        // buffer here; Slint still receives RGBA directly in image_from_rgba.
        let mut format = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut format)?;
        let mut bgra = Vec::with_capacity(rgba.len());
        for pixel in rgba.chunks_exact(4) {
            bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
        frame.WritePixels(height, width * 4, &bgra)?;
        frame.Commit()?;
        encoder.Commit()?;
    }
    Ok(())
}

fn image_thumb(
    factory: &IWICImagingFactory,
    path: &Path,
) -> windows::core::Result<(Vec<u8>, u32, u32)> {
    let wide_path = wide(path);
    unsafe {
        let decoder = factory.CreateDecoderFromFilename(
            PCWSTR::from_raw(wide_path.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnLoad,
        )?;
        let frame = decoder.GetFrame(0)?;
        let mut width = 0u32;
        let mut height = 0u32;
        frame.GetSize(&mut width, &mut height)?;
        let (sw, sh) = cover_crop(width, height);
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&frame, sw, sh, WICBitmapInterpolationModeFant)?;
        // 32bppRGBA is straight (non-premultiplied) alpha: PNG/GIF/WebP edge
        // pixels keep their own RGB values and are not darkened, and alpha is
        // passed through unchanged to Slint's Rgba8Pixel.
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppRGBA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let stride = THUMB_WIDTH * 4;
        let mut rgba = vec![0u8; (stride * THUMB_HEIGHT) as usize];
        converter.CopyPixels(&crop_rect(sw, sh), stride, &mut rgba)?;
        Ok((rgba, width, height))
    }
}

fn copy_video_frame(data: &[u8], width: u32, height: u32, stride: i32) -> Vec<u8> {
    let source_ar = width as f32 / height as f32;
    let target_ar = THUMB_WIDTH as f32 / THUMB_HEIGHT as f32;
    let (crop_w, crop_h) = if source_ar > target_ar {
        (height as f32 * target_ar, height as f32)
    } else {
        (width as f32, width as f32 / target_ar)
    };
    let left = (width as f32 - crop_w) / 2.0;
    let top = (height as f32 - crop_h) / 2.0;
    // MF_MT_DEFAULT_STRIDE is signed: positive = top-down rows, negative =
    // bottom-up rows. Only bottom-up frames need the vertical flip.
    let row_stride = (stride.unsigned_abs() as usize).max(width as usize * 4);
    let flip = stride < 0;
    let mut out = vec![0u8; (THUMB_WIDTH * THUMB_HEIGHT * 4) as usize];
    for y in 0..THUMB_HEIGHT as usize {
        let source_y = (top + y as f32 * crop_h / THUMB_HEIGHT as f32) as usize;
        let source_y = source_y.min(height as usize - 1);
        let source_row = if flip {
            height as usize - 1 - source_y
        } else {
            source_y
        };
        for x in 0..THUMB_WIDTH as usize {
            let source_x = (left + x as f32 * crop_w / THUMB_WIDTH as f32) as usize;
            let src = source_row * row_stride + source_x.min(width as usize - 1) * 4;
            let dst = (y * THUMB_WIDTH as usize + x) * 4;
            // RGB32 is BGRX in memory: swizzle to RGBA and force alpha=255
            // because the X byte is undefined.
            out[dst] = data[src + 2];
            out[dst + 1] = data[src + 1];
            out[dst + 2] = data[src];
            out[dst + 3] = 255;
        }
    }
    out
}

/// Read one decoded RGB32 video frame plus its dimensions and the file's
/// duration and the signed row stride. Used both for the thumbnail
/// (cover-cropped to THUMB size) and for the full-resolution poster PNG
/// written next to a video so its first frame can be applied as the desktop
/// wallpaper when no animation engine is available. `seek_ticks` is a
/// presentation time in 100-ns units (0 for the first frame; duration/10 ≈
/// near-end which is what the thumbnail uses).
fn read_video_sample(
    path: &Path,
    seek_ticks: i64,
) -> windows::core::Result<(Vec<u8>, u32, u32, u64, i32)> {
    let wide_path = wide(path);
    unsafe {
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 1)?;
        let attributes = attributes.ok_or_else(|| {
            windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
        })?;
        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromURL(PCWSTR::from_raw(wide_path.as_ptr()), &attributes)?;
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        reader.SetStreamSelection(stream, true)?;
        let native = reader.GetNativeMediaType(stream, 0)?;
        let packed = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let width = (packed >> 32) as u32;
        let height = (packed & 0xffff_ffff) as u32;
        if width == 0 || height == 0 {
            return Err(windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_FAIL,
            ));
        }

        let duration = match reader.GetPresentationAttribute(
            MF_SOURCE_READER_MEDIASOURCE.0 as u32,
            &MF_PD_DURATION,
        ) {
            Ok(value) => value.Anonymous.Anonymous.Anonymous.uhVal,
            Err(_) => 10_000_000,
        };
        let seek = PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_I8,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: PROPVARIANT_0_0_0 { hVal: seek_ticks },
                }),
            },
        };
        let _ = reader.SetCurrentPosition(&GUID::zeroed(), &seek);

        let output = MFCreateMediaType()?;
        output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        output.SetUINT64(&MF_MT_FRAME_SIZE, packed)?;
        reader.SetCurrentMediaType(stream, None, &output)?;
        let output_type = reader.GetCurrentMediaType(stream)?;
        let output_size = output_type.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(packed);
        let frame_width = (output_size >> 32) as u32;
        let frame_height = (output_size & 0xffff_ffff) as u32;
        // Signed stride decides orientation. MF_MT_DEFAULT_STRIDE is a UINT32
        // containing a signed LONG. Positive means the first stored row is
        // the top row; negative means bottom-up. Missing attribute falls back
        // to MF's packed top-down default.
        let stride = match output_type.GetUINT32(&MF_MT_DEFAULT_STRIDE) {
            Ok(value) => value as i32,
            Err(_) => (frame_width as i32).saturating_mul(4),
        };

        let mut sample = None;
        let mut flags = 0u32;
        let mut actual_stream = 0u32;
        for _ in 0..240 {
            reader.ReadSample(
                stream,
                0,
                Some(&mut actual_stream),
                Some(&mut flags),
                None,
                Some(&mut sample),
            )?;
            if sample.is_some() || (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                break;
            }
        }
        let sample = sample.ok_or_else(|| {
            windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
        })?;
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut pointer = std::ptr::null_mut();
        let mut maximum = 0u32;
        let mut current = 0u32;
        buffer.Lock(&mut pointer, Some(&mut maximum), Some(&mut current))?;
        let bytes = if current > 0 {
            std::slice::from_raw_parts(pointer, current as usize)
        } else {
            std::slice::from_raw_parts(pointer, maximum as usize)
        };
        let needed = frame_width as usize * frame_height as usize * 4;
        if frame_width == 0 || frame_height == 0 || bytes.len() < needed {
            buffer.Unlock()?;
            let _ = MFShutdown();
            return Err(windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_FAIL,
            ));
        }
        // Copy the raw RGB32 frame out from the locked MF buffer so we can
        // unlock before any further work. The frame is BGRA-in-memory (the
        // MFVideoFormat_RGB32 subtype is actually BGRX); copy_video_frame and
        // flip_to_rgba handle the byte order and row direction.
        let frame = bytes[..needed].to_vec();
        buffer.Unlock()?;
        let _ = MFShutdown();
        Ok((frame, frame_width, frame_height, duration, stride))
    }
}

/// Convert a raw MFVideoFormat_RGB32 frame (BGRX, one u32 per pixel) to RGBA
/// at the same resolution. The thumbnail path uses `copy_video_frame` (which
/// also cover-crops); this is the no-crop variant used for the full-resolution
/// poster PNG. Rows are flipped only when the signed stride is negative.
fn flip_to_rgba(data: &[u8], width: u32, height: u32, stride: i32) -> Vec<u8> {
    let row_stride = (stride.unsigned_abs() as usize).max(width as usize * 4);
    let flip = stride < 0;
    let mut out = vec![0u8; width as usize * height as usize * 4];
    for y in 0..height as usize {
        let source_row = if flip { height as usize - 1 - y } else { y };
        for x in 0..width as usize {
            let src = source_row * row_stride + x * 4;
            let dst = (y * width as usize + x) * 4;
            out[dst] = data[src + 2]; // R
            out[dst + 1] = data[src + 1]; // G
            out[dst + 2] = data[src]; // B
            out[dst + 3] = 255; // A (RGB32 is opaque; X byte undefined)
        }
    }
    out
}

fn video_thumb(path: &Path) -> windows::core::Result<(Vec<u8>, u32, u32, u64)> {
    // Thumbnail reads near the end of the file (the spec's choice, kept here)
    // so the picked frame is more likely to be a representative shot than a
    // black leader. We need the duration first to compute the seek, so do a
    // tiny throwaway read at 0 to learn it, then re-read at duration/10.
    let (_, _, _, duration, _) = read_video_sample(path, 0)?;
    let seek = (duration / 10) as i64;
    let (frame, frame_width, frame_height, _, stride) = read_video_sample(path, seek)?;
    eprintln!(
        "video stride: {} -> {:+} bytes/row ({})",
        path.display(),
        stride,
        if stride < 0 { "bottom-up, flip rows" } else { "top-down, no flip" }
    );
    let rgba = copy_video_frame(&frame, frame_width, frame_height, stride);
    // Return the native dimensions (width/height) for the caption, alongside
    // the cropped thumbnail bytes.
    let native_width = frame_width;
    let native_height = frame_height;
    Ok((rgba, native_width, native_height, duration))
}

/// Write a full-resolution poster PNG for a video, drawn from its first frame.
/// The PNG lives next to the video as `<thumb>.poster.png` and is what
/// `set_desktop_wallpaper` applies for a Video item, since there is no single
/// Win32 call to animate the desktop. Returns the poster path on success.
pub fn video_poster_png(item: &LibraryItem) -> Result<PathBuf, String> {
    let _com = ComGuard::new();
    let path = PathBuf::from(&item.path);
    let (frame, width, height, _duration, stride) =
        read_video_sample(&path, 0).map_err(|error| {
            format!(
                "Media Foundation HRESULT 0x{:08X} ({}) for {}",
                error.code().0,
                error,
                item.path
            )
        })?;
    eprintln!(
        "video poster stride: {} -> {:+} bytes/row ({})",
        path.display(),
        stride,
        if stride < 0 { "bottom-up, flip rows" } else { "top-down, no flip" }
    );
    let rgba = flip_to_rgba(&frame, width, height, stride);
    let factory = factory().map_err(|error| {
        format!("WIC factory HRESULT 0x{:08X} ({})", error.code().0, error)
    })?;
    // Reuse the thumbnail id namespace: poster sits next to the .png thumb.
    let poster = PathBuf::from(&item.thumb).with_extension("poster.png");
    if let Some(parent) = poster.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    save_rgba_png(&factory, &poster, &rgba, width, height).map_err(|error| {
        format!(
            "poster PNG HRESULT 0x{:08X} ({})",
            error.code().0,
            error
        )
    })?;
    Ok(poster)
}

pub fn decode_thumbnail(item: &LibraryItem) -> Result<ThumbResult, String> {
    let _com = ComGuard::new();
    let path = PathBuf::from(&item.path);
    let factory = factory().map_err(|error| {
        format!("WIC factory HRESULT 0x{:08X} ({}) for {}", error.code().0, error, item.path)
    })?;
    let result = if item.kind == "Video" {
        video_thumb(&path).map_err(|error| {
            format!(
                "Media Foundation HRESULT 0x{:08X} ({}) for {}",
                error.code().0,
                error,
                item.path
            )
        })?
    } else {
        let (rgba, width, height) = image_thumb(&factory, &path).map_err(|error| {
            format!(
                "WIC decode HRESULT 0x{:08X} ({}) for {}",
                error.code().0,
                error,
                item.path
            )
        })?;
        (rgba, width, height, 0)
    };

    let caption = if item.kind == "Video" {
        let seconds = (result.3 / 10_000_000).max(1);
        let ext = extension(&path).to_uppercase();
        format!("{} \u{00b7} {} s \u{00b7} {}\u{00d7}{}", ext, seconds, result.1, result.2)
    } else {
        let ext = extension(&path).to_uppercase();
        let note = if item.kind == "Gif" {
            " \u{00b7} first frame"
        } else {
            ""
        };
        format!("{} \u{00b7} {}\u{00d7}{}{}", ext, result.1, result.2, note)
    };

    let cache = PathBuf::from(&item.thumb);
    if let Some(parent) = cache.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(error) = save_rgba_png(&factory, &cache, &result.0, THUMB_WIDTH, THUMB_HEIGHT) {
        eprintln!("thumbnail cache HRESULT 0x{:08X} ({})", error.code().0, error);
    }

    Ok(ThumbResult {
        id: item.id,
        caption,
        width: THUMB_WIDTH,
        height: THUMB_HEIGHT,
        rgba: result.0,
    })
}

pub fn load_cached_thumbnail(path: &str) -> Option<(Vec<u8>, u32, u32)> {
    let _com = ComGuard::new();
    let factory = factory().ok()?;
    let wide_path: Vec<u16> = Path::new(path)
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR::from_raw(wide_path.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnLoad,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let mut width = 0u32;
        let mut height = 0u32;
        frame.GetSize(&mut width, &mut height).ok()?;
        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppRGBA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let stride = width * 4;
        let mut rgba = vec![0u8; (stride * height) as usize];
        converter
            .CopyPixels(
                &WICRect {
                    X: 0,
                    Y: 0,
                    Width: width as i32,
                    Height: height as i32,
                },
                stride,
                &mut rgba,
            )
            .ok()?;
        Some((rgba, width, height))
    }
}

pub fn is_missing(item: &LibraryItem) -> bool {
    !Path::new(&item.path).exists()
}

/// Result of an attempt to set the desktop wallpaper.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SetWallpaperResult {
    /// Image applied via SystemParametersInfoW(SPI_SETDESKWALLPAPER).
    AppliedImage,
    /// A video was selected. We extracted its first frame to a poster PNG and
    /// applied that as the desktop wallpaper — Windows has no single Win32
    /// call to animate the desktop, and the animation engine (design spec §11)
    /// is not wired here, so this is the honest "the desktop visibly changed"
    /// path. The desktop shows the video's first frame, not a black screen.
    AppliedPoster,
    /// A GIF was applied. SystemParametersInfoW renders only the first frame
    /// of an animated GIF; the desktop shows that still frame.
    AppliedGifFirstFrame,
    /// The file is gone from disk (missing flag was set).
    Missing,
    /// SystemParametersInfoW returned an HRESULT, or the poster extraction
    /// failed before we could call it.
    Failed,
}

/// Apply a library item as the desktop wallpaper.
///
/// For images this calls `SystemParametersInfoW(SPI_SETDESKWALLPAPER, ...)`,
/// the documented Win32 way to set the wallpaper and broadcast
/// `WM_SETTINGCHANGE` so Explorer picks it up immediately. Since Windows 8 the
/// call accepts JPG/PNG/WEBP paths directly; no BMP conversion is needed on
/// the caller side.
///
/// For videos there is no single Win32 call to animate the desktop. Rather
/// than silently no-op (which is what the user reported as "videos don't
/// work"), we extract the first frame to a PNG via Media Foundation and apply
/// *that* as the wallpaper — so the desktop visibly changes to a frame from
/// the video. Full animation needs the engine (design spec §11); this is the
/// best the GUI can do alone, and it is no longer a dead click.
///
/// For GIFs, SystemParametersInfoW accepts the .gif path directly but renders
/// only the first frame; we pass the path through and report
/// `AppliedGifFirstFrame` so the caller can tell the user it is a still frame.
pub fn set_desktop_wallpaper(item: &LibraryItem) -> SetWallpaperResult {
    if item.missing || !Path::new(&item.path).exists() {
        return SetWallpaperResult::Missing;
    }

    // Videos: extract a poster PNG and apply that, since there is no Win32
    // call to animate the desktop.
    let apply_path: PathBuf = if item.kind == "Video" {
        match video_poster_png(item) {
            Ok(poster) => poster,
            Err(message) => {
                eprintln!("video poster failed: {}", message);
                return SetWallpaperResult::Failed;
            }
        }
    } else {
        PathBuf::from(&item.path)
    };

    let wide_path: Vec<u16> = apply_path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let action: SYSTEM_PARAMETERS_INFO_ACTION = SPI_SETDESKWALLPAPER;
    let flags: SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS = SPIF_UPDATEINIFILE | SPIF_SENDCHANGE;
    // pvparam is a pointer to the wide, NUL-terminated path string read by
    // SPI_SETDESKWALLPAPER. The `windows` crate (0.62.2) types it as
    // `Option<*mut c_void>`: `Some(ptr)` for a value, `None` for a boolean
    // action. Wallpapers are always a path string, so we always pass `Some`.
    // The path is read-only data but the signature requires `*mut`, so cast
    // through `*mut` (we never write through it).
    let pvparam = Some(wide_path.as_ptr() as *mut std::ffi::c_void);
    // ui_param is unused for SPI_SETDESKWALLPAPER; pass 0.
    let ok = unsafe {
        SystemParametersInfoW(action, 0, pvparam, flags).is_ok()
    };
    if !ok {
        return SetWallpaperResult::Failed;
    }
    match item.kind.as_str() {
        "Video" => SetWallpaperResult::AppliedPoster,
        "Gif" => SetWallpaperResult::AppliedGifFirstFrame,
        _ => SetWallpaperResult::AppliedImage,
    }
}

// Reserved for callers that want a single-threaded shared handle (not used by
// the GUI main binary, which wraps LibraryState in Arc<Mutex<...>> instead).
#[allow(dead_code)]
pub type SharedState = Rc<RefCell<LibraryState>>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // set_var/remove_var touch process-wide state; keep tests serialized.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn temp_dir(tag: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rusty_gui_{}_{}_{}",
            tag,
            std::process::id(),
            stamp
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn item(id: i64, title: &str, dir: &Path) -> LibraryItem {
        let source = dir.join(format!("source_{}.jpg", id));
        let thumb = dir.join(format!("thumb_{}.png", id));
        std::fs::write(&source, b"source").unwrap();
        std::fs::write(&thumb, b"thumb").unwrap();
        LibraryItem {
            id,
            path: source.to_string_lossy().to_string(),
            title: title.to_string(),
            kind: "Image".to_string(),
            caption: "JPG".to_string(),
            thumb: thumb.to_string_lossy().to_string(),
            added: 1,
            missing: false,
        }
    }

    fn state_with(dir: &Path) -> LibraryState {
        LibraryState {
            items: vec![item(1, "First", dir), item(2, "Second", dir)],
            active_id: 1,
        }
    }

    #[test]
    fn rename_trims_rejects_empty_and_caps_length() {
        let dir = temp_dir("rename");
        let mut state = state_with(&dir);
        assert_eq!(rename(&mut state, 1, "  New Name  ").unwrap(), "New Name");
        assert_eq!(state.items[0].title, "New Name");

        assert!(rename(&mut state, 1, "   ").is_err());
        assert_eq!(state.items[0].title, "New Name");
        assert!(rename(&mut state, 99, "Ghost").is_err());

        let long = "x".repeat(100);
        let stored = rename(&mut state, 1, &long).unwrap();
        assert_eq!(stored.chars().count(), MAX_TITLE_LEN);
        assert_eq!(state.items[0].title, stored);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_deletes_item_and_thumb_but_not_source() {
        let dir = temp_dir("remove");
        let mut state = state_with(&dir);
        let source = PathBuf::from(&state.items[0].path);
        let thumb = PathBuf::from(&state.items[0].thumb);
        assert!(source.exists() && thumb.exists());

        remove(&mut state, 1).unwrap();
        assert_eq!(state.items.len(), 1);
        assert_eq!(state.items[0].id, 2);
        assert!(!thumb.exists());
        assert!(source.exists(), "wallpaper file on disk must survive");
        assert!(remove(&mut state, 99).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_of_active_clears_active_id() {
        let dir = temp_dir("active");
        let mut state = state_with(&dir);
        assert_eq!(state.active_id, 1);
        remove(&mut state, 1).unwrap();
        assert_eq!(state.active_id, 0);

        let mut state = state_with(&dir);
        state.active_id = 2;
        remove(&mut state, 1).unwrap();
        assert_eq!(state.active_id, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_and_remove_round_trip_through_library_json() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = temp_dir("persist");
        let appdata = dir.join("appdata");
        let local = dir.join("local");
        std::fs::create_dir_all(&appdata).unwrap();
        std::fs::create_dir_all(&local).unwrap();
        let old_app = std::env::var_os("APPDATA");
        let old_local = std::env::var_os("LOCALAPPDATA");
        std::env::set_var("APPDATA", &appdata);
        std::env::set_var("LOCALAPPDATA", &local);

        let mut state = state_with(&dir);
        rename(&mut state, 1, "  Round Trip  ").unwrap();
        remove(&mut state, 2).unwrap();
        save(&state);

        let loaded = load();
        assert_eq!(loaded.items.len(), 1);
        assert_eq!(loaded.items[0].title, "Round Trip");
        assert_eq!(loaded.active_id, 1);
        assert!(!loaded.items[0].missing);

        match old_app {
            Some(value) => std::env::set_var("APPDATA", value),
            None => std::env::remove_var("APPDATA"),
        }
        match old_local {
            Some(value) => std::env::set_var("LOCALAPPDATA", value),
            None => std::env::remove_var("LOCALAPPDATA"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
