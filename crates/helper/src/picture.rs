//! Pictures from the friend's PC: decoded, checked and encoded afresh, so
//! nothing but plain pixels reaches Claude. Also converts between the pixels
//! Claude sees and the pixels on the friend's screen.

use std::io::Cursor;

use deskside_core::sight;
use image::{ImageFormat, ImageReader, Limits};
use serde_json::Value;

pub struct Picture {
    pub bytes: Vec<u8>,
    pub kind: &'static str,
    pub width: u32,
    pub height: u32,
}

pub fn sanitise(bytes: &[u8], live: bool) -> Result<Picture, String> {
    // Only the two formats the friend's app produces, and never by guessing.
    let format = match bytes {
        [0x89, b'P', b'N', b'G', ..] => ImageFormat::Png,
        [0xff, 0xd8, 0xff, ..] => ImageFormat::Jpeg,
        _ => return Err("the friend's PC sent something that is not a picture".into()),
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(8_192);
    limits.max_image_height = Some(8_192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut picture = reader
        .decode()
        .map_err(|e| format!("the picture could not be read: {e}"))?
        .to_rgb8();
    if !live && !sight::fits(picture.width(), picture.height()) {
        // The friend's side should have done this already.
        let (width, height) = sight::fit(picture.width(), picture.height());
        picture = image::imageops::resize(&picture, width, height, image::imageops::FilterType::Triangle);
    }
    let (width, height) = picture.dimensions();
    let mut out = Vec::new();
    let failed = |e: image::ImageError| format!("the picture could not be prepared: {e}");
    let kind = if format == ImageFormat::Jpeg || live {
        let quality = if live { 70 } else { 90 };
        picture
            .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality))
            .map_err(failed)?;
        "image/jpeg"
    } else {
        picture
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .map_err(failed)?;
        "image/png"
    };
    Ok(Picture {
        bytes: out,
        kind,
        width,
        height,
    })
}

/// What the last screenshot showed, to turn Claude's coordinates into real
/// ones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// x, y, width, height on the friend's desktop.
    pub area: [i32; 4],
    pub width: u32,
    pub height: u32,
}

impl Frame {
    pub fn new(info: &Value, picture: &Picture) -> Option<Self> {
        let area: Vec<i32> = info["area"]
            .as_array()?
            .iter()
            .filter_map(|v| i32::try_from(v.as_i64()?).ok())
            .collect();
        let area: [i32; 4] = area.try_into().ok()?;
        (area[2] > 0 && area[3] > 0).then_some(Self {
            area,
            width: picture.width,
            height: picture.height,
        })
    }

    /// From a pixel in the picture to a pixel on the friend's desktop.
    pub fn to_screen(self, x: f64, y: f64) -> Result<(i32, i32), String> {
        let (w, h) = (f64::from(self.width), f64::from(self.height));
        if !(0.0..=w).contains(&x) || !(0.0..=h).contains(&y) {
            return Err(format!(
                "({x}, {y}) is outside the last screenshot, which is {}×{}",
                self.width, self.height
            ));
        }
        // Aim for the middle of the source pixels this picture pixel covers.
        let map = |at: f64, size: f64, start: i32, len: i32| {
            start + (((at.min(size - 1.0) + 0.5) * f64::from(len) / size).floor() as i32).min(len - 1)
        };
        Ok((
            map(x, w, self.area[0], self.area[2]),
            map(y, h, self.area[1], self.area[3]),
        ))
    }

    pub fn to_picture(self, x: i32, y: i32) -> Option<(u32, u32)> {
        let inside = |at: i32, start: i32, len: i32| (start..start + len).contains(&at);
        (inside(x, self.area[0], self.area[2]) && inside(y, self.area[1], self.area[3])).then(|| {
            let map = |at: i32, start: i32, len: i32, size: u32| {
                ((f64::from(at - start) + 0.5) * f64::from(size) / f64::from(len)) as u32
            };
            (
                map(x, self.area[0], self.area[2], self.width),
                map(y, self.area[1], self.area[3], self.height),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_that_is_too_large_for_claude_is_shrunk_here() {
        let mut png = Vec::new();
        image::RgbImage::new(1456, 910)
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let clean = sanitise(&png, false).unwrap();
        assert!(sight::fits(clean.width, clean.height));
        let frame = Frame {
            area: [0, 0, 1920, 1200],
            width: clean.width,
            height: clean.height,
        };
        let (x, y) = frame
            .to_screen(f64::from(clean.width) - 1.0, f64::from(clean.height) - 1.0)
            .unwrap();
        assert!(x > 1917 && y > 1197, "the last pixel is still the corner: {x},{y}");
    }

    #[test]
    fn clicks_land_where_claude_pointed() {
        // A second monitor to the left, shown at 1456×819.
        let frame = Frame {
            area: [-2560, 0, 2560, 1440],
            width: 1456,
            height: 819,
        };
        assert_eq!(frame.to_screen(0.0, 0.0).unwrap(), (-2560, 0));
        assert_eq!(frame.to_screen(728.0, 409.5).unwrap(), (-1280, 720));
        let (x, y) = frame.to_screen(1456.0, 819.0).unwrap();
        assert!(x < 0 && y < 1440, "the far edge stays on that monitor: {x},{y}");
        assert!(frame.to_screen(1500.0, 10.0).is_err());
        for (x, y) in [(10, 10), (700, 400), (1455, 818)] {
            let (sx, sy) = frame.to_screen(f64::from(x), f64::from(y)).unwrap();
            assert_eq!(frame.to_picture(sx, sy), Some((x, y)));
        }
        assert_eq!(frame.to_picture(5, 5), None);
    }

    #[test]
    fn only_real_pictures_pass() {
        assert!(sanitise(b"<svg onload=alert(1)>", false).is_err());
        assert!(sanitise(b"\x89PNG but not really", false).is_err());
        let mut png = Vec::new();
        image::RgbImage::new(20, 10)
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        png.extend_from_slice(b"hidden trailing data");
        let clean = sanitise(&png, false).unwrap();
        assert_eq!((clean.width, clean.height, clean.kind), (20, 10, "image/png"));
        assert!(!clean.bytes.windows(6).any(|w| w == b"hidden"));
    }
}
