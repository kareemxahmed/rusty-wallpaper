// Dev-only objective visibility / sharpness / orientation probe.
// Grabs one composed desktop frame with DXGI Desktop Duplication.
#![allow(non_snake_case)]

use std::ffi::c_void;
use std::path::PathBuf;
use windows::core::Interface;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication,
};
use windows::Win32::Graphics::Imaging::{
    IWICImagingFactory, CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, WICRect,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};

const REGIONS: [(&str, f64, f64, f64, f64); 4] = [
    ("top_left_icons", 0.02, 0.02, 0.22, 0.28),
    ("right_edge", 0.93, 0.10, 0.99, 0.90),
    ("bottom_right", 0.82, 0.75, 0.98, 0.97),
    ("centre_right", 0.66, 0.35, 0.92, 0.65),
];
const SHARP_REGION: (f64, f64, f64, f64) = (0.93, 0.10, 0.99, 0.90);
const POINTS: [(&str, f64, f64); 6] = [
    ("top_left", 0.05, 0.05),
    ("top_right", 0.95, 0.05),
    ("bottom_left", 0.05, 0.95),
    ("bottom_right", 0.95, 0.95),
    ("centre", 0.50, 0.25),
    ("stripe", 0.07, 0.50),
];

struct Pixels {
    width: u32,
    height: u32,
    stride: u32,
    data: Vec<u8>,
}

impl Pixels {
    fn rgb(&self, x: u32, y: u32) -> (u8, u8, u8) {
        let i = y as usize * self.stride as usize + x as usize * 4;
        (self.data[i + 2], self.data[i + 1], self.data[i])
    }
    fn stats(&self, x0: u32, y0: u32, x1: u32, y1: u32) -> (f64, f64, f64, f64) {
        let mut min = 255.0f64;
        let mut max = 0.0f64;
        let mut sum = 0.0f64;
        let mut sum2 = 0.0f64;
        let mut diff = 0.0f64;
        let mut n = 0u64;
        let mut dn = 0u64;
        for y in y0..y1 {
            for x in x0..x1 {
                let (r, g, b) = self.rgb(x, y);
                let yv = 0.2126 * r as f64 + 0.7152 * g as f64 + 0.0722 * b as f64;
                min = min.min(yv);
                max = max.max(yv);
                sum += yv;
                sum2 += yv * yv;
                n += 1;
                if x + 1 < x1 {
                    let (r2, g2, b2) = self.rgb(x + 1, y);
                    let y2 = 0.2126 * r2 as f64 + 0.7152 * g2 as f64 + 0.0722 * b2 as f64;
                    diff += (yv - y2).abs();
                    dn += 1;
                }
            }
        }
        if n == 0 {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let mean = sum / n as f64;
        let variance = (sum2 / n as f64 - mean * mean).max(0.0);
        (min, max, variance.sqrt(), diff / dn.max(1) as f64)
    }
}

fn load_source(path: &PathBuf) -> Result<Pixels, String> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("WIC factory HRESULT=0x{:08X}", e.code().0))?;
        let p: Vec<u16> = path.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
        let decoder = factory
            .CreateDecoderFromFilename(
                windows::core::PCWSTR::from_raw(p.as_ptr()),
                None,
                windows::Win32::Foundation::GENERIC_READ,
                windows::Win32::Graphics::Imaging::WICDecodeMetadataCacheOnLoad,
            )
            .map_err(|e| format!("CreateDecoderFromFilename HRESULT=0x{:08X}", e.code().0))?;
        let frame = decoder.GetFrame(0).map_err(|e| format!("GetFrame HRESULT=0x{:08X}", e.code().0))?;
        let mut w = 0u32;
        let mut h = 0u32;
        frame.GetSize(&mut w, &mut h).map_err(|e| format!("GetSize HRESULT=0x{:08X}", e.code().0))?;
        let converter = factory.CreateFormatConverter().map_err(|e| e.to_string())?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppBGRA,
                windows::Win32::Graphics::Imaging::WICBitmapDitherTypeNone,
                None,
                0.0,
                windows::Win32::Graphics::Imaging::WICBitmapPaletteTypeCustom,
            )
            .map_err(|e| e.to_string())?;
        let stride = w * 4;
        let mut data = vec![0u8; (stride * h) as usize];
        converter
            .CopyPixels(
                &WICRect { X: 0, Y: 0, Width: w as i32, Height: h as i32 },
                stride,
                &mut data,
            )
            .map_err(|e| e.to_string())?;
        Ok(Pixels { width: w, height: h, stride, data })
    }
}

fn print_stats(label: &str, px: &Pixels, x0: u32, y0: u32, x1: u32, y1: u32) {
    let (mn, mx, sd, ad) = px.stats(x0, y0, x1, y1);
    println!(
        "PROBE_SHARP {} rect=({},{},{},{}) y_min={:.1} y_max={:.1} y_std={:.1} adj_diff={:.1}",
        label, x0, y0, x1, y1, mn, mx, sd, ad
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut source: Option<PathBuf> = None;
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--image" {
            source = args.get(i + 1).map(PathBuf::from);
            i += 2;
        } else {
            i += 1;
        }
    }
    unsafe {
        let _com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let src = source.as_ref().and_then(|p| load_source(p).ok());
        if let Some(s) = &src {
            println!("PROBE_SOURCE {}x{} stride={}", s.width, s.height, s.stride);
            let x0 = (s.width as f64 * SHARP_REGION.0) as u32;
            let y0 = (s.height as f64 * SHARP_REGION.1) as u32;
            let x1 = (s.width as f64 * SHARP_REGION.2) as u32;
            let y1 = (s.height as f64 * SHARP_REGION.3) as u32;
            print_stats("source", s, x0, y0, x1, y1);
            for (name, fx0, fy0, fx1, fy1) in REGIONS {
                let ax0 = (s.width as f64 * fx0) as u32;
                let ay0 = (s.height as f64 * fy0) as u32;
                let ax1 = (s.width as f64 * fx1) as u32;
                let ay1 = (s.height as f64 * fy1) as u32;
                let mut sr = 0u64;
                let mut sg = 0u64;
                let mut sb = 0u64;
                let mut n = 0u64;
                for yy in ay0..ay1 {
                    for xx in ax0..ax1 {
                        let (r, g, b) = s.rgb(xx, yy);
                        sr += r as u64;
                        sg += g as u64;
                        sb += b as u64;
                        n += 1;
                    }
                }
                let (r, g, b) = (
                    sr as f64 / n as f64,
                    sg as f64 / n as f64,
                    sb as f64 / n as f64,
                );
                println!(
                    "PROBE_SOURCE_REGION {} rect=({},{},{},{}) mean_r={:.1} mean_g={:.1} mean_b={:.1} hex={:02X}{:02X}{:02X}",
                    name, ax0, ay0, ax1, ay1, r, g, b,
                    r.round() as u8, g.round() as u8, b.round() as u8
                );
            }
        }

        let factory: IDXGIFactory1 = match CreateDXGIFactory1() {
            Ok(f) => f,
            Err(e) => {
                eprintln!("PROBE CreateDXGIFactory1 failed HRESULT=0x{:08X}", e.code().0);
                std::process::exit(5);
            }
        };
        let mut device = None;
        let mut context = None;
        if let Err(e) = D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            Default::default(),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            7,
            Some(&mut device),
            None,
            Some(&mut context),
        ) {
            eprintln!("PROBE D3D11CreateDevice failed HRESULT=0x{:08X}", e.code().0);
            std::process::exit(5);
        }
        let device = device.unwrap();
        let context = context.unwrap();

        let mut duplication = None;
        for a in 0..8u32 {
            let adapter: IDXGIAdapter1 = match factory.EnumAdapters1(a) {
                Ok(ad) => ad,
                Err(_) => break,
            };
            for o in 0..4u32 {
                let output = match adapter.EnumOutputs(o) {
                    Ok(out) => out,
                    Err(_) => break,
                };
                let output1: IDXGIOutput1 = match output.cast() {
                    Ok(v) => v,
                    Err(_) => break,
                };
                match output1.DuplicateOutput(&device) {
                    Ok(dup) => {
                        duplication = Some(dup);
                        break;
                    }
                    Err(e) => eprintln!(
                        "PROBE DuplicateOutput adapter={} output={} HRESULT=0x{:08X}",
                        a, o, e.code().0
                    ),
                }
            }
            if duplication.is_some() {
                break;
            }
        }
        let dup = match duplication {
            Some(d) => d,
            None => {
                eprintln!("PROBE Desktop Duplication unavailable");
                std::process::exit(5);
            }
        };
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        let mut acquired = false;
        for _ in 0..10 {
            match dup.AcquireNextFrame(1000, &mut info, &mut resource) {
                Ok(()) => {
                    acquired = true;
                    break;
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => continue,
                Err(e) => {
                    eprintln!("PROBE AcquireNextFrame HRESULT=0x{:08X}", e.code().0);
                    if e.code() == DXGI_ERROR_ACCESS_LOST {
                        eprintln!("PROBE access lost");
                    }
                    std::process::exit(5);
                }
            }
        }
        if !acquired {
            eprintln!("PROBE AcquireNextFrame timed out");
            std::process::exit(5);
        }
        let desktop: ID3D11Texture2D = match resource
            .as_ref()
            .and_then(|r| r.cast::<ID3D11Texture2D>().ok())
        {
            Some(t) => t,
            None => {
                let _ = dup.ReleaseFrame();
                std::process::exit(5);
            }
        };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        desktop.GetDesc(&mut desc);
        let (w, h) = (desc.Width, desc.Height);
        let mut staging_desc = D3D11_TEXTURE2D_DESC::default();
        staging_desc.Width = w;
        staging_desc.Height = h;
        staging_desc.MipLevels = 1;
        staging_desc.ArraySize = 1;
        staging_desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        staging_desc.SampleDesc = DXGI_SAMPLE_DESC { Count: 1, Quality: 0 };
        staging_desc.Usage = D3D11_USAGE_STAGING;
        staging_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging_opt = None;
        if let Err(e) = device.CreateTexture2D(&staging_desc, None, Some(&mut staging_opt)) {
            eprintln!("PROBE CreateTexture2D HRESULT=0x{:08X}", e.code().0);
            std::process::exit(5);
        }
        let staging = staging_opt.unwrap();
        context.CopyResource(&staging, &desktop);
        let mut mapped = Default::default();
        if let Err(e) = context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) {
            eprintln!("PROBE Map HRESULT=0x{:08X}", e.code().0);
            std::process::exit(5);
        }
        let screen = Pixels {
            width: w,
            height: h,
            stride: mapped.RowPitch,
            data: std::slice::from_raw_parts(
                mapped.pData as *const u8,
                mapped.RowPitch as usize * h as usize,
            )
            .to_vec(),
        };
        println!("PROBE desktop={}x{} pitch={}", w, h, mapped.RowPitch);

        for (name, fx0, fy0, fx1, fy1) in REGIONS {
            let x0 = (w as f64 * fx0) as u32;
            let y0 = (h as f64 * fy0) as u32;
            let x1 = (w as f64 * fx1) as u32;
            let y1 = (h as f64 * fy1) as u32;
            let mut sr = 0u64;
            let mut sg = 0u64;
            let mut sb = 0u64;
            let mut n = 0u64;
            for y in y0..y1 {
                for x in x0..x1 {
                    let (r, g, b) = screen.rgb(x, y);
                    sr += r as u64;
                    sg += g as u64;
                    sb += b as u64;
                    n += 1;
                }
            }
            let (r, g, b) = (
                sr as f64 / n as f64,
                sg as f64 / n as f64,
                sb as f64 / n as f64,
            );
            println!(
                "PROBE_REGION {} rect=({},{},{},{}) mean_r={:.1} mean_g={:.1} mean_b={:.1} hex={:02X}{:02X}{:02X}",
                name, x0, y0, x1, y1, r, g, b,
                r.round() as u8, g.round() as u8, b.round() as u8
            );
        }
        let sx0 = (w as f64 * SHARP_REGION.0) as u32;
        let sy0 = (h as f64 * SHARP_REGION.1) as u32;
        let sx1 = (w as f64 * SHARP_REGION.2) as u32;
        let sy1 = (h as f64 * SHARP_REGION.3) as u32;
        print_stats("screen", &screen, sx0, sy0, sx1, sy1);

        for (name, fx, fy) in POINTS {
            let x = (w as f64 * fx) as u32;
            let y = (h as f64 * fy) as u32;
            let got = screen.rgb(x, y);
            if let Some(s) = &src {
                let sx = (s.width as f64 * fx) as u32;
                let sy = (s.height as f64 * fy) as u32;
                let want = s.rgb(sx.min(s.width - 1), sy.min(s.height - 1));
                let ok = got.0.abs_diff(want.0) <= 3
                    && got.1.abs_diff(want.1) <= 3
                    && got.2.abs_diff(want.2) <= 3;
                println!(
                    "PROBE_POINT {} at=({},{}) got={:02X}{:02X}{:02X} expected={:02X}{:02X}{:02X} pass={}",
                    name, x, y, got.0, got.1, got.2, want.0, want.1, want.2, ok as u32
                );
            } else {
                println!(
                    "PROBE_POINT {} at=({},{}) got={:02X}{:02X}{:02X} expected=n/a pass=n/a",
                    name, x, y, got.0, got.1, got.2
                );
            }
        }
        context.Unmap(&staging, 0);
        let _ = dup.ReleaseFrame();
        CoUninitialize();
    }
}
