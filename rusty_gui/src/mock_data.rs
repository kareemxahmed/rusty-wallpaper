// Replaceable mock wallpaper data. Engine data can later populate the same
// fields. Colours are 0xRRGGBB triplets for a three-stop thumbnail gradient.

#[derive(Clone, Copy)]
pub struct WallpaperData {
    pub id: i32,
    pub title: &'static str,
    pub caption: &'static str,
    pub kind: &'static str,
    pub colors: [u32; 3],
    // Used by src/bin/snapshot.rs to pick the active card for geometry shots.
    #[allow(dead_code)]
    pub active: bool,
}

pub fn all() -> Vec<WallpaperData> {
    vec![
        WallpaperData { id: 1,  title: "Sunset Drive",  caption: "MP4 \u{00b7} 42 s",         kind: "Video", colors: [0xff7a3d, 0xffb56b, 0x6b2d5c], active: false },
        WallpaperData { id: 2,  title: "Nebula Drift",  caption: "WebM \u{00b7} 30 s",        kind: "Video", colors: [0x3b1d6e, 0x9b5de5, 0x00bbf9], active: false },
        WallpaperData { id: 3,  title: "Aurora Coast",  caption: "JPG \u{00b7} 3840\u{00d7}2160",  kind: "Image", colors: [0x0b3d5c, 0x2ec4b6, 0xb8f3d2], active: true  },
        WallpaperData { id: 4,  title: "City Lights",   caption: "MP4 \u{00b7} 18 s",         kind: "Video", colors: [0x101a33, 0x2b5c9b, 0xf4a261], active: false },
        WallpaperData { id: 5,  title: "Snow Peak",     caption: "PNG \u{00b7} 2560\u{00d7}1440",  kind: "Image", colors: [0x6c7a89, 0xb8c5d1, 0xf7fbff], active: false },
        WallpaperData { id: 6,  title: "Desert Dunes",  caption: "WebP \u{00b7} 3000\u{00d7}2000",  kind: "Image", colors: [0xc97b3c, 0xe8b56d, 0x7a3b2e], active: false },
        WallpaperData { id: 7,  title: "Ocean Calm",    caption: "MP4 \u{00b7} 60 s",         kind: "Video", colors: [0x04345c, 0x118ab2, 0x8ecae6], active: false },
        WallpaperData { id: 8,  title: "Forest Path",   caption: "JPG \u{00b7} 3840\u{00d7}2160",  kind: "Image", colors: [0x1b4332, 0x40916c, 0xb7e4c7], active: false },
        WallpaperData { id: 9,  title: "Morning Haze",  caption: "PNG \u{00b7} 2560\u{00d7}1440",  kind: "Image", colors: [0xd9a8a0, 0xf2d7c4, 0x8a6f8f], active: false },
        WallpaperData { id: 10, title: "Neon Alley",    caption: "WebM \u{00b7} 24 s",        kind: "Video", colors: [0x1a0b2e, 0xff2d95, 0x00e5ff], active: false },
        WallpaperData { id: 11, title: "Alpine Lake",   caption: "JPG \u{00b7} 3840\u{00d7}2160",  kind: "Image", colors: [0x144552, 0x2a9d8f, 0xe9c46a], active: false },
        WallpaperData { id: 12, title: "Ember Sky",     caption: "MP4 \u{00b7} 35 s",         kind: "Video", colors: [0x370617, 0xf48c06, 0xffba08], active: false },
        WallpaperData { id: 13, title: "Blue Hour",     caption: "WebP \u{00b7} 3000\u{00d7}2000",  kind: "Image", colors: [0x0b1d51, 0x3a6ea5, 0x9bb8d3], active: false },
        WallpaperData { id: 14, title: "Canyon Run",    caption: "WebM \u{00b7} 47 s",        kind: "Video", colors: [0x7f3f2e, 0xcb997e, 0xead7b7], active: false },
        WallpaperData { id: 15, title: "Paper Snow",    caption: "PNG \u{00b7} 2560\u{00d7}1440",  kind: "Image", colors: [0x7f8fa6, 0xd2dce9, 0xffffff], active: false },
        WallpaperData { id: 16, title: "Violet Storm",  caption: "MP4 \u{00b7} 52 s",         kind: "Video", colors: [0x150e28, 0x6b4fd1, 0x2f5ec2], active: false },
    ]
}

pub fn color(rgb: u32) -> slint::Color {
    slint::Color::from_rgb_u8(
        ((rgb >> 16) & 0xff) as u8,
        ((rgb >> 8) & 0xff) as u8,
        (rgb & 0xff) as u8,
    )
}
