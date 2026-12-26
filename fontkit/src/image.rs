//! Load a picture into one grey byte per pixel.
//!
//! The kind comes from the first bytes of the file, not from its name.  A
//! picture that is larger than the memory limit is refused before it is
//! unpacked, so a small file cannot fill the memory.

use std::fmt;
use std::io::Cursor;
use std::path::Path;

use image::{ImageFormat, ImageReader};

/// The largest picture the tools read, in pixels.
pub const MAX_PIXELS: usize = 120_000_000;

/// A grey picture: one byte per pixel, `width * height` bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub gray: Vec<u8>,
}

impl Picture {
    #[inline]
    pub fn pixel(&self, x: usize, y: usize) -> u8 {
        self.gray[y * self.width + x]
    }
}

/// The file is not a picture this tool can read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureError(pub String);

impl fmt::Display for PictureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for PictureError {}

/// Name the file kind from its first bytes, whatever the name says.
pub fn sniff_kind(data: &[u8]) -> &'static str {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if data.starts_with(b"\xff\xd8\xff") {
        "jpeg"
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        "gif"
    } else if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        "webp"
    } else if data.starts_with(b"BM") {
        "bmp"
    } else if data.len() >= 12 && &data[4..8] == b"ftyp" {
        "mp4"
    } else if data.len() >= 4 && &data[0..4] == b"\x1aE\xdf\xa3" {
        "webm"
    } else if data.len() >= 4 && &data[0..4] == b"wOFF" {
        "woff"
    } else if data.len() >= 4 && &data[0..4] == b"wOF2" {
        "woff2"
    } else if data.starts_with(b"OTTO") || data.starts_with(b"\x00\x01\x00\x00") {
        "ttf"
    } else {
        "unknown"
    }
}

/// True when the bytes start like a picture this crate can decode.
pub fn is_picture_kind(kind: &str) -> bool {
    matches!(kind, "png" | "jpeg" | "gif" | "webp" | "bmp")
}

/// Read a picture from bytes and turn it into grey.
pub fn load_bytes(data: &[u8]) -> Result<Picture, PictureError> {
    if data.is_empty() {
        return Err(PictureError("the picture is empty".into()));
    }
    let kind = sniff_kind(data);
    if !is_picture_kind(kind) {
        return Err(PictureError(format!(
            "this is a {kind} file, not a picture this tool can read"
        )));
    }
    // Check the size in the header first.  A small compressed file can say it
    // is 100000 x 100000, and that must not become a large allocation.
    let reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|error| PictureError(format!("the picture cannot be opened: {error}")))?;
    let (width, height) = reader
        .into_dimensions()
        .map_err(|error| PictureError(format!("the picture size cannot be read: {error}")))?;
    let pixels = (width as usize).saturating_mul(height as usize);
    if pixels == 0 {
        return Err(PictureError("the picture has no pixels".into()));
    }
    if pixels > MAX_PIXELS {
        return Err(PictureError(
            "the picture is too large (over 120 million pixels)".into(),
        ));
    }
    let decoded = image::load_from_memory_with_format(data, to_format(kind))
        .map_err(|error| PictureError(format!("the picture data is damaged: {error}")))?;
    let luma = decoded.to_luma8();
    Ok(Picture {
        width: luma.width() as usize,
        height: luma.height() as usize,
        gray: luma.into_raw(),
    })
}

fn to_format(kind: &str) -> ImageFormat {
    match kind {
        "png" => ImageFormat::Png,
        "jpeg" => ImageFormat::Jpeg,
        "gif" => ImageFormat::Gif,
        "webp" => ImageFormat::WebP,
        "bmp" => ImageFormat::Bmp,
        _ => ImageFormat::Png,
    }
}

/// Load a picture file and shrink it so its long side is at most `max_side`.
pub fn load_image(path: &Path, max_side: usize) -> Result<Picture, PictureError> {
    let data = std::fs::read(path)
        .map_err(|error| PictureError(format!("cannot read {}: {error}", path.display())))?;
    let picture = load_bytes(&data)?;
    if max_side == 0 || picture.width.max(picture.height) <= max_side {
        return Ok(picture);
    }
    Ok(shrink(&picture, max_side))
}

/// Shrink a picture by skipping pixels.  Skipping keeps sharp letter edges.
/// It returns the same picture when it is already small enough.
pub fn shrink(picture: &Picture, max_side: usize) -> Picture {
    let longest = picture.width.max(picture.height);
    if max_side == 0 || longest <= max_side {
        return picture.clone();
    }
    let factor = longest as f64 / max_side as f64;
    let width = ((picture.width as f64) / factor).floor().max(1.0) as usize;
    let height = ((picture.height as f64) / factor).floor().max(1.0) as usize;
    let mut gray = Vec::with_capacity(width * height);
    for y in 0..height {
        let source_y = ((y as f64) * factor)
            .floor()
            .min((picture.height - 1) as f64) as usize;
        for x in 0..width {
            let source_x = ((x as f64) * factor)
                .floor()
                .min((picture.width - 1) as f64) as usize;
            gray.push(picture.gray[source_y * picture.width + source_x]);
        }
    }
    Picture {
        width,
        height,
        gray,
    }
}

/// Encode a grey picture as PNG bytes.  Used for the preview in a subset.
/// The PNG stays grey, so it needs one third of the memory of an RGB copy.
pub fn encode_png(picture: &Picture) -> Result<Vec<u8>, PictureError> {
    let buffer = image::GrayImage::from_raw(
        picture.width as u32,
        picture.height as u32,
        picture.gray.clone(),
    )
    .ok_or_else(|| PictureError("the preview has a bad size".into()))?;
    let mut out = Vec::new();
    image::DynamicImage::ImageLuma8(buffer)
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|error| PictureError(format!("the preview cannot be written: {error}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_comes_from_the_bytes() {
        assert_eq!(sniff_kind(b"\x89PNG\r\n\x1a\nxxxx"), "png");
        assert_eq!(sniff_kind(b"\xff\xd8\xff\xe0xxxx"), "jpeg");
        assert_eq!(sniff_kind(b"GIF89axxxx"), "gif");
        assert_eq!(sniff_kind(b"RIFF\0\0\0\0WEBPVP8 "), "webp");
        assert_eq!(sniff_kind(b"BMxxxxxxxx"), "bmp");
        assert_eq!(sniff_kind(b"hello"), "unknown");
    }

    #[test]
    fn a_plain_picture_survives_a_png_round_trip() {
        let picture = Picture {
            width: 4,
            height: 2,
            gray: vec![0, 40, 80, 120, 160, 200, 240, 255],
        };
        let encoded = encode_png(&picture).expect("encode");
        let loaded = load_bytes(&encoded).expect("decode");
        assert_eq!((loaded.width, loaded.height), (4, 2));
        // PNG is lossless, so every grey value comes back.
        assert_eq!(loaded.gray, picture.gray);
    }

    #[test]
    fn a_bad_file_is_refused() {
        assert!(load_bytes(b"not a picture").is_err());
        assert!(load_bytes(b"").is_err());
    }

    #[test]
    fn shrink_keeps_the_ratio() {
        let picture = Picture {
            width: 100,
            height: 50,
            gray: vec![128; 5000],
        };
        let small = shrink(&picture, 10);
        assert_eq!((small.width, small.height), (10, 5));
        assert_eq!(small.gray.len(), 50);
    }
}
