// Dev-only geometry snapshot tool. Uses Slint's software renderer, so fonts
// and backdrop blur are intentionally absent. Not part of the GUI binary.
#[path = "../mock_data.rs"]
mod mock_data;

slint::include_modules!();

use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, PlatformError, WindowAdapter};
use std::rc::Rc;

struct SnapshotPlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for SnapshotPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in bytes {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

// Minimal PNG writer: RGB8, zlib stored (uncompressed) DEFLATE blocks.
fn write_png(path: &str, width: u32, height: u32, pixels: &[PremultipliedRgbaColor]) {
    let mut zlib = vec![0x78, 0x01];
    let mut adler_a = 1u32;
    let mut adler_b = 0u32;

    let row_len = 1 + (width as usize) * 3;
    for y in 0..height as usize {
        let mut row = Vec::with_capacity(row_len);
        row.push(0); // PNG filter: none
        for x in 0..width as usize {
            let p = pixels[y * width as usize + x];
            if p.alpha == 0 {
                row.extend_from_slice(&[0, 0, 0]);
            } else {
                let a = p.alpha as u32;
                let r = (p.red as u32 * 255 / a).min(255) as u8;
                let g = (p.green as u32 * 255 / a).min(255) as u8;
                let b = (p.blue as u32 * 255 / a).min(255) as u8;
                row.extend_from_slice(&[r, g, b]);
            }
        }
        for &byte in &row {
            adler_a = (adler_a + byte as u32) % 65521;
            adler_b = (adler_b + adler_a) % 65521;
        }
        let last = y + 1 == height as usize;
        zlib.push(if last { 1 } else { 0 });
        zlib.extend_from_slice(&(row.len() as u16).to_le_bytes());
        zlib.extend_from_slice(&(!(row.len() as u16)).to_le_bytes());
        zlib.extend_from_slice(&row);
    }
    zlib.extend_from_slice(&(((adler_b << 16) | adler_a) as u32).to_be_bytes());

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB

    let mut png = vec![137, 80, 78, 71, 13, 10, 26, 10];
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);

    std::fs::write(path, png).expect("write PNG");
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(SnapshotPlatform {
        window: window.clone(),
    }))?;

    let app = App::new()?;

    // DEV ONLY: override the active card and force hover/confirm/rename states.
    let args: Vec<String> = std::env::args().collect();
    let mut active_override: Option<i32> = None;
    let mut hover_id = -1;
    let mut confirm_id = -1;
    let mut rename_id = -1;
    for (index, arg) in args.iter().enumerate() {
        let next = || args.get(index + 1).and_then(|value| value.parse().ok());
        if arg == "--active" {
            active_override = next();
        } else if let Some(value) = arg.strip_prefix("--active=") {
            active_override = value.parse().ok();
        } else if arg == "--hover" {
            hover_id = next().unwrap_or(-1);
        } else if let Some(value) = arg.strip_prefix("--hover=") {
            hover_id = value.parse().unwrap_or(-1);
        } else if arg == "--confirm" {
            confirm_id = next().unwrap_or(-1);
        } else if let Some(value) = arg.strip_prefix("--confirm=") {
            confirm_id = value.parse().unwrap_or(-1);
        } else if arg == "--rename" {
            rename_id = next().unwrap_or(-1);
        } else if let Some(value) = arg.strip_prefix("--rename=") {
            rename_id = value.parse().unwrap_or(-1);
        }
    }
    app.set_hover_id(hover_id);
    app.set_confirm_id(confirm_id);
    app.set_rename_id(rename_id);

    // Populate the same mock data so the geometry snapshot shows the real grid.
    let mut rows = Vec::new();
    for item in mock_data::all() {
        rows.push(Wallpaper {
            id: item.id,
            title: slint::SharedString::from(item.title),
            caption: slint::SharedString::from(item.caption),
            kind: slint::SharedString::from(item.kind),
            c1: mock_data::color(item.colors[0]),
            c2: mock_data::color(item.colors[1]),
            c3: mock_data::color(item.colors[2]),
            thumb: slint::Image::default(),
            missing: false,
            added: item.id as i32,
        });
        if active_override.is_none() && item.active {
            app.set_active_id(item.id);
        }
        if active_override == Some(item.id) {
            app.set_active_id(item.id);
        }
    }
    app.set_wallpapers(slint::ModelRc::new(slint::VecModel::from(rows)));

    let mut suffix = active_override
        .map(|id| format!("_active{}", id))
        .unwrap_or_default();
    if hover_id >= 0 {
        suffix.push_str(&format!("_hover{}", hover_id));
    }
    if confirm_id >= 0 {
        suffix.push_str(&format!("_confirm{}", confirm_id));
    }
    if rename_id >= 0 {
        suffix.push_str(&format!("_rename{}", rename_id));
    }
    for (name, width, height) in [
        ("shell_1280x720", 1280u32, 720u32),
        ("shell_1680x1050", 1680u32, 1050u32),
    ] {
        let path = format!("{}{}.png", name, suffix);
        window.set_size(slint::PhysicalSize::new(width, height));
        window.request_redraw();
        let mut buffer = vec![PremultipliedRgbaColor::default(); (width * height) as usize];
        window.draw_if_needed(|renderer| {
            renderer.render(&mut buffer, width as usize);
        });
        write_png(&path, width, height, &buffer);
        println!("snapshot: {} ({}x{})", path, width, height);
    }

    drop(app);
    Ok(())
}
