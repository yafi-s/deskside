//! Seeing and using the friend's screen.
//!
//! All coordinates are physical pixels on the whole desktop, across monitors.

use std::io::Cursor;
use std::path::Path;

use deskside_core::sight;
use image::{DynamicImage, ImageFormat, ImageReader, RgbImage, imageops::FilterType};
use serde_json::{Value, json};

use crate::fail::{Fail, Result};
use crate::look;

#[cfg(windows)]
mod controls;
#[cfg(windows)]
mod input;
#[cfg(windows)]
mod screen;

#[cfg(windows)]
pub use self::{
    controls::{act as ui_act, tree as ui_tree},
    input::{hands, input, release_all, remind_window_of_pointer},
    screen::{focus, open, screenshot, settle, windows},
};

/// What Claude is doing with the mouse and keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hands {
    Move,
    Click,
    Keys,
}

/// An encoded picture and what it shows.
pub struct Shot {
    pub bytes: Vec<u8>,
    pub info: Value,
}

#[derive(Debug, Clone, Default)]
pub struct Target {
    pub display: Option<u32>,
    pub window: Option<u64>,
    pub region: Option<[i32; 4]>,
    pub want: Want,
}

/// What a picture is for, which decides how much it may weigh.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Want {
    /// Text must stay crisp.
    #[default]
    Sharp,
    /// For Claude, over a slow link: good enough to work with. Zooming in
    /// shows small text.
    Light,
    /// One of many frames for the live view.
    Live,
    /// The same over a slow link.
    LightLive,
}

/// The free relays pass on about 50 KB a second.
const LIGHT: usize = 90_000;

const PICTURES: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico"];

pub fn is_picture(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| PICTURES.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

/// Opens a picture file so Claude can look at it.
pub fn read_picture(path: &Path) -> Result<Shot> {
    let mut reader = ImageReader::open(path)
        .and_then(ImageReader::with_guessed_format)
        .map_err(|e| Fail::io(path, &e))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    reader.limits(limits);
    let picture = reader
        .decode()
        .map_err(|e| Fail::error(format!("{} could not be opened as a picture: {e}", path.display())))?;
    let (width, height) = (picture.width(), picture.height());
    let mut shot = encode(&picture.to_rgb8(), None, Want::Sharp)?;
    shot.info["text"] = json!(format!(
        "{} ({width}×{height}, {})",
        path.display(),
        look::size(std::fs::metadata(path).map_or(0, |m| m.len()))
    ));
    Ok(shot)
}

/// Shrinks and encodes for the purpose. The sharp kind is PNG, or JPEG for
/// busy pictures that would be huge.
fn encode(picture: &RgbImage, max_edge: Option<u32>, want: Want) -> Result<Shot> {
    let (width, height) = picture.dimensions();
    let size = match max_edge {
        None => sight::fit(width, height),
        Some(edge) => scaled(
            width,
            height,
            f64::from(edge.clamp(64, 4_096)) / f64::from(width.max(height).max(1)),
        ),
    };
    match want {
        Want::Sharp => {
            let small = shrink(picture, size, false);
            let mut png = Cursor::new(Vec::new());
            small.write_to(&mut png, ImageFormat::Png).map_err(|e| failed(&e))?;
            if png.get_ref().len() <= 1_500_000 {
                return Ok(shot("image/png", size, png.into_inner()));
            }
            Ok(shot("image/jpeg", size, jpeg(&small, 86)?))
        }
        Want::Live => Ok(shot("image/jpeg", size, jpeg(&shrink(picture, size, true), 62)?)),
        Want::LightLive => {
            let size = scaled(size.0, size.1, 800.0 / f64::from(size.0.max(size.1)));
            Ok(shot("image/jpeg", size, jpeg(&shrink(picture, size, true), 42)?))
        }
        Want::Light => {
            let small = shrink(picture, size, false);
            for quality in [75, 60, 45] {
                let bytes = jpeg(&small, quality)?;
                if bytes.len() <= LIGHT {
                    return Ok(shot("image/jpeg", size, bytes));
                }
            }
            let size = scaled(size.0, size.1, 0.72);
            Ok(shot("image/jpeg", size, jpeg(&shrink(picture, size, false), 50)?))
        }
    }
}

fn scaled(width: u32, height: u32, scale: f64) -> (u32, u32) {
    let side = |s: u32| ((f64::from(s) * scale.min(1.0)).round() as u32).max(1);
    (side(width), side(height))
}

fn shrink(picture: &RgbImage, (width, height): (u32, u32), quick: bool) -> DynamicImage {
    DynamicImage::ImageRgb8(if picture.dimensions() == (width, height) {
        picture.clone()
    } else if quick {
        image::imageops::thumbnail(picture, width, height)
    } else {
        image::imageops::resize(picture, width, height, FilterType::Triangle)
    })
}

fn jpeg(picture: &DynamicImage, quality: u8) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    picture
        .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality))
        .map_err(|e| failed(&e))?;
    Ok(out)
}

fn failed(error: &image::ImageError) -> Fail {
    Fail::error(format!("could not encode the picture: {error}"))
}

fn shot(kind: &str, (width, height): (u32, u32), bytes: Vec<u8>) -> Shot {
    Shot {
        info: json!({ "type": kind, "width": width, "height": height }),
        bytes,
    }
}

#[cfg(not(windows))]
mod elsewhere {
    use super::{Fail, Result, Shot, Target, Value};
    use deskside_core::protocol::{InputAction, UiAction};

    fn unsupported<T>() -> Result<T> {
        Err(Fail::error("seeing and using the screen only works on Windows so far"))
    }

    pub fn settle() {}
    pub fn screenshot(_: &Target, _: Option<u32>) -> Result<Shot> {
        unsupported()
    }
    pub fn windows() -> Result<Value> {
        unsupported()
    }
    pub fn focus(_: u64) -> Result<()> {
        unsupported()
    }
    pub fn open(_: &str) -> Result<()> {
        unsupported()
    }
    pub fn input(_: &InputAction) -> Result<()> {
        unsupported()
    }
    pub fn release_all() {}
    pub fn remind_window_of_pointer() -> bool {
        false
    }
    pub fn ui_tree(_: Option<u64>) -> Result<String> {
        unsupported()
    }
    pub fn ui_act(_: u32, _: &UiAction) -> Result<String> {
        unsupported()
    }
}
#[cfg(not(windows))]
pub use elsewhere::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_shrink_and_keep_their_shape() {
        let wide = RgbImage::from_pixel(4_000, 1_000, image::Rgb([9, 99, 9]));
        let sharp = encode(&wide, Some(1_000), Want::Sharp).unwrap();
        assert_eq!(sharp.info, json!({ "type": "image/png", "width": 1000, "height": 250 }));
        let back = image::load_from_memory(&sharp.bytes).unwrap().to_rgb8();
        assert_eq!(back.get_pixel(500, 100).0, [9, 99, 9]);
        let live = encode(&RgbImage::new(100, 50), Some(1_000), Want::Live).unwrap();
        assert_eq!(live.info["type"], "image/jpeg");
        assert_eq!(live.info["width"], 100, "small pictures are not enlarged");
    }

    #[test]
    fn a_slow_link_gets_a_light_picture() {
        // Something like a busy desktop: gradients with fine detail on top.
        let busy = RgbImage::from_fn(1_920, 1_080, |x, y| {
            let detail = if (x / 3 + y / 5) % 7 == 0 { 90 } else { 0 };
            image::Rgb([(x / 8) as u8, (y / 5) as u8, 60 + detail])
        });
        let light = encode(&busy, None, Want::Light).unwrap();
        assert!(light.bytes.len() < 150_000, "{} KB", light.bytes.len() / 1024);
        assert!(light.info["width"].as_u64().unwrap() > 1_000);
        let live = encode(&busy, Some(1_600), Want::LightLive).unwrap();
        assert!(live.bytes.len() < 60_000, "{} KB", live.bytes.len() / 1024);
    }

    #[test]
    fn a_picture_file_opens_and_a_fake_one_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("a.png");
        RgbImage::new(10, 10).save(&good).unwrap();
        assert!(is_picture(&good));
        assert_eq!(read_picture(&good).unwrap().info["width"], 10);
        let fake = dir.path().join("b.png");
        std::fs::write(&fake, "not a picture").unwrap();
        assert!(read_picture(&fake).is_err());
    }
}
