use gpui::RenderImage;
use image::{AnimationDecoder, Frame, ImageDecoder, codecs::gif::GifDecoder};
use serde::Deserialize;
use std::{
    io::Cursor,
    sync::{Arc, LazyLock},
    time::Duration,
};
use url::Url;

pub(super) const COUNT: usize = 12;
pub(super) type Response<T> = Result<T, &'static str>;
static CLIENT: LazyLock<ureq::Agent> =
    LazyLock::new(|| crate::update::agent(Duration::from_secs(15), 0));

#[derive(Clone, Deserialize)]
pub(super) struct Item {
    pub slug: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub creator: serde_json::Value,
    #[serde(default)]
    file: Files,
}
#[derive(Clone, Default, Deserialize)]
struct Files {
    hd: Option<Size>,
    md: Option<Size>,
    sm: Option<Size>,
    xs: Option<Size>,
}
#[derive(Clone, Deserialize)]
struct Size {
    gif: Option<Media>,
}
#[derive(Clone, Deserialize)]
struct Media {
    url: String,
}
#[derive(Deserialize)]
struct Envelope {
    data: Page,
}
#[derive(Deserialize)]
pub(super) struct Page {
    pub data: Vec<Item>,
    #[serde(default)]
    pub has_next: bool,
}

fn media_url(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str()
                .is_some_and(|h| h == "klipy.com" || h.ends_with(".klipy.com"))
    })
}
impl Item {
    fn url(&self, small: bool) -> Response<&str> {
        let Files { hd, md, sm, xs } = &self.file;
        let sizes = if small {
            [xs, sm, md, hd]
        } else {
            [hd, md, sm, xs]
        };
        sizes
            .into_iter()
            .flatten()
            .filter_map(|s| s.gif.as_ref())
            .map(|g| g.url.as_str())
            .find(|url| media_url(url))
            .ok_or("GIF unavailable")
    }
    pub fn link(&self) -> Response<&str> {
        self.url(false)
    }
    pub fn credit(&self) -> Option<&str> {
        self.creator
            .as_str()
            .or_else(|| self.creator["username"].as_str())
            .or_else(|| self.creator["name"].as_str())
    }
    pub fn download(&self) -> Response<Vec<u8>> {
        let bytes = get(self.link()?, 32 * 1024 * 1024)?;
        let decoder = GifDecoder::new(Cursor::new(&bytes)).map_err(|_| "Invalid GIF")?;
        let (w, h) = decoder.dimensions();
        if w == 0
            || h == 0
            || u64::from(w) * u64::from(h) > 16_000_000
            || bytes.last() != Some(&0x3b)
        {
            return Err("Invalid GIF");
        }
        Ok(bytes)
    }
    pub fn preview(&self) -> Response<Arc<RenderImage>> {
        decode(get(self.url(true)?, 3 * 1024 * 1024)?)
    }

    pub fn hover_preview(&self) -> Response<Animation> {
        decode_animation(get(self.url(true)?, 3 * 1024 * 1024)?, 64 * 1024 * 1024)
    }
}

fn get(url: &str, limit: u64) -> Response<Vec<u8>> {
    CLIENT
        .get(url)
        .call()
        .map_err(|e| match e {
            ureq::Error::StatusCode(401 | 403) => "Check your KLIPY API key",
            ureq::Error::StatusCode(429) => "KLIPY limit reached. Try again later.",
            _ => "Couldn’t reach KLIPY",
        })?
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|_| "Couldn’t load GIF data")
}

pub(super) fn fetch(query: String, page: usize, saved: Option<Vec<String>>) -> Response<Page> {
    let key = crate::ui::klipy_key::load().ok_or(crate::ui::klipy_key::MISSING)?;
    let method = if saved.is_some() {
        "items"
    } else if query.is_empty() {
        "trending"
    } else {
        "search"
    };
    let mut url = Url::parse("https://api.klipy.com/api/v1/").unwrap();
    url.path_segments_mut()
        .unwrap()
        .pop_if_empty()
        .extend([key.as_str(), "gifs", method]);
    if let Some(slugs) = &saved {
        url.query_pairs_mut().append_pair("slugs", &slugs.join(","));
    } else {
        url.query_pairs_mut()
            .append_pair("page", &page.to_string())
            .append_pair("per_page", &COUNT.to_string());
        if !query.is_empty() {
            url.query_pairs_mut().append_pair("q", &query);
        }
    }
    let mut result = serde_json::from_slice::<Envelope>(&get(url.as_str(), 2 * 1024 * 1024)?)
        .map_err(|_| "Unexpected KLIPY response")?
        .data;
    if let Some(slugs) = saved {
        result
            .data
            .sort_by_key(|it| slugs.iter().position(|id| id == &it.slug));
    }
    Ok(result)
}

pub(super) struct Animation {
    pub image: Arc<RenderImage>,
    frame_ends_ms: Vec<u64>,
}

impl Animation {
    fn new(frames: Vec<Frame>) -> Self {
        let mut end = 0;
        let frame_ends_ms = frames
            .iter()
            .map(|frame| {
                let ms = Duration::from(frame.delay()).as_millis() as u64;
                // Avoid a busy timer loop for GIFs with unspecified delays.
                end += if ms == 0 { 20 } else { ms };
                end
            })
            .collect();
        Self {
            image: Arc::new(RenderImage::new(frames)),
            frame_ends_ms,
        }
    }

    pub fn frame_at(&self, elapsed: Duration) -> (usize, Option<Duration>) {
        if self.frame_ends_ms.len() < 2 {
            return (0, None);
        }
        let cycle = *self.frame_ends_ms.last().unwrap();
        let position = (elapsed.as_millis() % u128::from(cycle)) as u64;
        let index = self.frame_ends_ms.partition_point(|&end| end <= position);
        (
            index,
            Some(Duration::from_millis(self.frame_ends_ms[index] - position)),
        )
    }
}

fn decoder(bytes: Vec<u8>) -> Response<GifDecoder<Cursor<Vec<u8>>>> {
    let decoder = GifDecoder::new(Cursor::new(bytes)).map_err(|_| "Invalid preview")?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w > 640 || h > 640 {
        return Err("Preview too large");
    }
    Ok(decoder)
}

fn bgra(frame: Result<Frame, image::ImageError>) -> Response<Frame> {
    let mut frame = frame.map_err(|_| "Invalid frame")?;
    for pixel in frame.buffer_mut().pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(frame)
}

fn decode(bytes: Vec<u8>) -> Response<Arc<RenderImage>> {
    let first = decoder(bytes)?
        .into_frames()
        .next()
        .ok_or("Empty preview")?;
    Ok(Arc::new(RenderImage::new([bgra(first)?])))
}

fn decode_animation(bytes: Vec<u8>, budget: u32) -> Response<Animation> {
    let decoder = decoder(bytes)?;
    let (w, h) = decoder.dimensions();
    let limit = budget / (w * h * 4);
    let mut frames = Vec::new();
    for frame in decoder.into_frames() {
        if frames.len() >= limit as usize {
            return Err("Preview too large");
        }
        frames.push(bgra(frame)?);
    }
    if frames.is_empty() {
        return Err("Empty preview");
    }
    Ok(Animation::new(frames))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hover_decodes_the_whole_animation_and_rejects_excessive_memory() {
        let mut bytes = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            for _ in 0..150 {
                encoder
                    .encode_frame(image::Frame::new(image::RgbaImage::from_pixel(
                        2,
                        2,
                        image::Rgba([20, 80, 130, 255]),
                    )))
                    .unwrap();
            }
        }
        assert_eq!(decode(bytes.clone()).unwrap().frame_count(), 1);
        assert_eq!(
            decode_animation(bytes.clone(), 64 * 1024 * 1024)
                .unwrap()
                .image
                .frame_count(),
            150
        );
        assert!(decode_animation(bytes, 16).is_err());
    }
    #[test]
    fn selects_original_and_small_preview() {
        let json=br#"{"data":{"data":[{"slug":"cat","file":{"hd":{"gif":{"url":"https://static.klipy.com/full.gif?a=b"}},"xs":{"gif":{"url":"https://static.klipy.com/tiny.gif"}}}}],"has_next":true}}"#;
        let page = serde_json::from_slice::<Envelope>(json).unwrap().data;
        assert!(page.has_next);
        assert_eq!(
            page.data[0].link().unwrap(),
            "https://static.klipy.com/full.gif?a=b"
        );
        assert!(page.data[0].url(true).unwrap().ends_with("tiny.gif"));
        assert!(!media_url("https://fakeklipy.com/image.gif"));
    }
    #[test]
    fn grid_preview_retains_only_the_first_frame() {
        let mut bytes = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut bytes);
            for _ in 0..3 {
                enc.encode_frame(image::Frame::new(image::RgbaImage::new(8, 8)))
                    .unwrap();
            }
        }
        assert_eq!(decode(bytes).unwrap().frame_count(), 1);
        assert!(decode(vec![1, 2, 3]).is_err());
    }

    #[test]
    fn playback_targets_frame_boundaries_and_skips_elapsed_frames() {
        let ms = Duration::from_millis;
        let frame = |delay| {
            Frame::from_parts(
                image::RgbaImage::new(2, 2),
                0,
                0,
                image::Delay::from_numer_denom_ms(delay, 1),
            )
        };
        assert_eq!(
            Animation::new(vec![frame(150)]).frame_at(ms(800)),
            (0, None)
        );
        let animation = Animation::new(vec![frame(150), frame(70), frame(0)]);
        assert_eq!(animation.frame_at(ms(0)), (0, Some(ms(150))));
        assert_eq!(animation.frame_at(ms(149)), (0, Some(ms(1))));
        assert_eq!(animation.frame_at(ms(150)), (1, Some(ms(70))));
        assert_eq!(animation.frame_at(ms(239)), (2, Some(ms(1))));
        assert_eq!(animation.frame_at(ms(460)), (2, Some(ms(20))));
        assert_eq!(animation.frame_at(ms(480)), (0, Some(ms(150))));
    }
}
