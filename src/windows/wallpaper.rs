use notify::{RecursiveMode, Watcher};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const FALLBACK: u64 = (0x3c3531 << 32) | 0xffbe8c;
static PALETTE: AtomicU64 = AtomicU64::new(FALLBACK);

pub fn palette() -> (u32, u32) {
    let packed = PALETTE.load(Ordering::Relaxed);
    ((packed >> 32) as u32, packed as u32)
}

fn wallpaper_path() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("Microsoft/Windows/Themes/TranscodedWallpaper"),
    )
}

// Watch the directory because Windows can replace the image by renaming a new file.
pub fn watch() -> Option<(notify::RecommendedWatcher, async_channel::Receiver<()>)> {
    watch_file(wallpaper_path()?)
}

fn watch_file(path: PathBuf) -> Option<(notify::RecommendedWatcher, async_channel::Receiver<()>)> {
    let directory = path.parent()?.to_owned();
    let (tx, rx) = async_channel::bounded(1);
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event
            && !event.kind.is_access()
            && (event.need_rescan() || event.paths.contains(&path))
        {
            let _ = tx.try_send(());
        }
    })
    .ok()?;
    watcher
        .watch(&directory, RecursiveMode::NonRecursive)
        .ok()?;
    Some((watcher, rx))
}

pub fn load() -> bool {
    let Some((base, accent)) = wallpaper_path().and_then(|path| sample(&path)) else {
        return false;
    };
    let packed = (u64::from(base) << 32) | u64::from(accent);
    PALETTE.swap(packed, Ordering::Relaxed) != packed
}

fn sample(file: &Path) -> Option<(u32, u32)> {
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
    let color = |base, scale: u64| {
        sum.iter().fold(0u32, |rgb, c| {
            (rgb << 8) | (base + (u64::from(*c) * scale / u64::from(weight) / 255) as u32)
        })
    };
    Some((color(14, 48), color(116, 139)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallpaper_replacement_triggers_a_new_sample() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("TranscodedWallpaper");
        let write = |path: &Path, color| {
            image::RgbImage::from_pixel(4, 4, image::Rgb(color))
                .save_with_format(path, image::ImageFormat::Png)
                .unwrap()
        };
        write(&file, [0, 0, 255]);
        assert_eq!(sample(&file), Some((0x0e0e3e, 0x7474ff)));
        let temp = dir.path().join("next");
        write(&temp, [255, 0, 0]);
        let (_watcher, events) = watch_file(file.clone()).unwrap();
        std::fs::rename(temp, &file).unwrap();
        let start = std::time::Instant::now();
        while events.try_recv().is_err() {
            assert!(
                start.elapsed() < std::time::Duration::from_secs(3),
                "replacement event timed out"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(sample(&file), Some((0x3e0e0e, 0xff7474)));
    }
}
