use base64::{Engine, engine::general_purpose::STANDARD};
use image::{DynamicImage, ImageFormat, ImageReader, Limits, codecs::jpeg::JpegEncoder};
use std::io::Cursor;
use thiserror::Error;

const MAX_INPUT: usize = 12 * 1024 * 1024;
const TARGET_BYTES: usize = 1024 * 1024;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MediaError {
    #[error("图片未附带原图或缩略图")]
    Missing,
    #[error("图片超过处理上限")]
    TooLarge,
    #[error("图片损坏或格式不受支持")]
    Invalid,
}

pub struct EncodedImage {
    pub jpeg: Vec<u8>,
}

impl EncodedImage {
    pub fn data_url(&self) -> String {
        format!("data:image/jpeg;base64,{}", STANDARD.encode(&self.jpeg))
    }
}

pub fn prepare(
    original: Option<&str>,
    thumbnail: Option<&str>,
    longest_edge: u32,
) -> Result<EncodedImage, MediaError> {
    match original {
        Some(data) => convert(data, longest_edge)
            .or_else(|error| thumbnail.map_or(Err(error), |data| convert(data, longest_edge))),
        None => thumbnail.map_or(Err(MediaError::Missing), |data| convert(data, longest_edge)),
    }
}

fn convert(encoded: &str, longest_edge: u32) -> Result<EncodedImage, MediaError> {
    if encoded.len() > MAX_INPUT.div_ceil(3) * 4 {
        return Err(MediaError::TooLarge);
    }
    let data = STANDARD.decode(encoded).map_err(|_| MediaError::Invalid)?;
    if data.len() > MAX_INPUT {
        return Err(MediaError::TooLarge);
    }
    let reader = ImageReader::new(Cursor::new(data.as_slice()))
        .with_guessed_format()
        .map_err(|_| MediaError::Invalid)?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP | ImageFormat::Gif)
    ) {
        return Err(MediaError::Invalid);
    }
    let format = reader.format().ok_or(MediaError::Invalid)?;
    let (width, height) = reader.into_dimensions().map_err(|_| MediaError::Invalid)?;
    if u64::from(width) * u64::from(height) > 16_000_000 {
        return Err(MediaError::TooLarge);
    }
    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(10_000);
    limits.max_image_height = Some(10_000);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|error| match error {
        image::ImageError::Limits(_) => MediaError::TooLarge,
        _ => MediaError::Invalid,
    })?;
    let edge = longest_edge.clamp(64, 1536);
    let mut image = decoded.thumbnail(edge, edge).into_rgba8();
    for pixel in image.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = ((u16::from(*channel) * alpha + 255 * (255 - alpha)) / 255) as u8;
        }
    }
    let small = DynamicImage::ImageRgba8(image).into_rgb8();
    let mut jpeg = Vec::new();
    for quality in [85, 72, 58] {
        jpeg.clear();
        JpegEncoder::new_with_quality(&mut jpeg, quality)
            .encode_image(&small)
            .map_err(|_| MediaError::Invalid)?;
        if jpeg.len() <= TARGET_BYTES {
            return Ok(EncodedImage { jpeg });
        }
    }
    Err(MediaError::TooLarge)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_invalid_and_oversized() {
        assert!(matches!(
            prepare(None, None, 1536),
            Err(MediaError::Missing)
        ));
        assert!(matches!(
            prepare(Some("invalid"), None, 1536),
            Err(MediaError::Invalid)
        ));
        let huge = "0".repeat(MAX_INPUT.div_ceil(3) * 4 + 1);
        assert!(matches!(
            prepare(Some(&huge), None, 1536),
            Err(MediaError::TooLarge)
        ));
    }

    #[test]
    fn reencodes_a_thumbnail_when_original_is_invalid() {
        let image = DynamicImage::new_rgb8(128, 79);
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, ImageFormat::Png).unwrap();
        let result = prepare(
            Some("invalid"),
            Some(&STANDARD.encode(png.into_inner())),
            64,
        )
        .unwrap();
        assert_eq!(image::load_from_memory(&result.jpeg).unwrap().width(), 64);
        assert!(result.data_url().starts_with("data:image/jpeg;base64,"));
    }
}
