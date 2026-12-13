use std::{path::PathBuf, sync::OnceLock};

static PALETTE: OnceLock<(u32, u32)> = OnceLock::new();
const FALLBACK: (u32, u32) = (0x3c3531, 0xffbe8c);

pub fn palette() -> (u32, u32) {
    PALETTE.get().copied().unwrap_or(FALLBACK)
}

pub fn load() {
    PALETTE.get_or_init(|| sample().unwrap_or(FALLBACK));
}

fn sample() -> Option<(u32, u32)> {
    let file = PathBuf::from(std::env::var_os("APPDATA")?)
        .join("Microsoft/Windows/Themes/TranscodedWallpaper");
    let image = image::ImageReader::open(file)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?
        .thumbnail(32, 32)
        .to_rgb8();
    let mut sum = [0u32; 3];
    let mut weight = 0;
    for pixel in image.pixels() {
        let [r, g, b] = pixel.0;
        let w = 1 + u32::from(r.max(g).max(b) - r.min(g).min(b));
        for (total, c) in sum.iter_mut().zip(pixel.0) {
            *total += u32::from(c) * w;
        }
        weight += w;
    }
    if weight == 0 {
        return None;
    }
    let color = |base, scale: u32| {
        sum.iter().fold(0u32, |rgb, c| {
            (rgb << 8) | (base + c * scale / weight / 255)
        })
    };
    Some((color(14, 48), color(116, 139)))
}
