use gpui::RenderImage;
use image::{AnimationDecoder, ImageDecoder, codecs::gif::GifDecoder};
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
    pub fn preview(&self) -> Response<Preview> {
        decode(get(self.url(true)?, 3 * 1024 * 1024)?)
    }

    pub fn hover_preview(&self) -> Response<Preview> {
        decode_with_budget(
            get(self.url(true)?, 3 * 1024 * 1024)?,
            64 * 1024 * 1024,
            true,
        )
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

pub(super) struct Preview {
    pub poster: Arc<RenderImage>,
    pub animation: Option<Arc<RenderImage>>,
}
fn decode(bytes: Vec<u8>) -> Response<Preview> {
    decode_with_budget(bytes, 4 * 1024 * 1024, false)
}

fn decode_with_budget(bytes: Vec<u8>, budget: u32, complete: bool) -> Response<Preview> {
    let decoder = GifDecoder::new(Cursor::new(bytes)).map_err(|_| "Invalid preview")?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w > 640 || h > 640 {
        return Err("Preview too large");
    }
    let limit = budget / (w * h * 4);
    let limit = if complete { limit } else { limit.min(120) };
    let mut frames = Vec::new();
    for frame in decoder.into_frames() {
        if frames.len() >= limit as usize {
            if complete {
                return Err("Preview too large");
            }
            break;
        }
        let mut frame = frame.map_err(|_| "Invalid frame")?;
        for pixel in frame.buffer_mut().pixels_mut() {
            pixel.0.swap(0, 2);
        }
        frames.push(frame);
    }
    let first = frames.first().ok_or("Empty preview")?.clone();
    Ok(Preview {
        poster: Arc::new(RenderImage::new([first])),
        animation: (frames.len() > 1).then(|| Arc::new(RenderImage::new(frames))),
    })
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
        assert_eq!(
            decode(bytes.clone())
                .unwrap()
                .animation
                .unwrap()
                .frame_count(),
            120
        );
        assert_eq!(
            decode_with_budget(bytes.clone(), 64 * 1024 * 1024, true)
                .unwrap()
                .animation
                .unwrap()
                .frame_count(),
            150
        );
        assert!(decode_with_budget(bytes, 16, true).is_err());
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
    fn animated_preview_has_a_static_poster() {
        let mut bytes = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut bytes);
            for _ in 0..3 {
                enc.encode_frame(image::Frame::new(image::RgbaImage::new(8, 8)))
                    .unwrap();
            }
        }
        let preview = decode(bytes).unwrap();
        assert_eq!(preview.poster.frame_count(), 1);
        assert_eq!(preview.animation.unwrap().frame_count(), 3);
        assert!(decode(vec![1, 2, 3]).is_err());
    }
}
