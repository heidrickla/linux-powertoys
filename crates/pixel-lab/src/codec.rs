use std::{borrow::Cow, io::Cursor};

use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageFormat, ImageReader,
    codecs::png::PngEncoder, metadata::Orientation,
};

use crate::{CLEAR, Error, MAX_EDGE, MAX_PIXELS, RgbaImage, check_dimensions};

const MAX_INPUT_BYTES: usize = 32 * 1024 * 1024;
const DECODER_ALLOC_LIMIT: u64 = 256 * 1024 * 1024;

/// Decode limits. Values above the defaults are clamped to the defaults.
/// The byte limit applies to the input slice, and the pixel limits apply before orientation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_input_bytes: usize,
    pub max_width: u32,
    pub max_height: u32,
    pub max_pixels: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_input_bytes: MAX_INPUT_BYTES,
            max_width: MAX_EDGE,
            max_height: MAX_EDGE,
            max_pixels: MAX_PIXELS,
        }
    }
}

/// Decode PNG, JPEG, or static WebP from memory and apply EXIF orientation.
/// The result contains pixels only. An animated PNG yields its default image.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<RgbaImage, Error> {
    if bytes.len() > limits.max_input_bytes.min(MAX_INPUT_BYTES) {
        return Err(Error::InputTooLarge);
    }

    let format = image::guess_format(bytes).map_err(|_| Error::UnsupportedFormat)?;
    match format {
        ImageFormat::Png | ImageFormat::Jpeg => {}
        ImageFormat::WebP => check_webp(bytes, limits)?,
        _ => return Err(Error::UnsupportedFormat),
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut decoder_limits = image::Limits::default();
    decoder_limits.max_image_width = Some(limits.max_width.min(MAX_EDGE));
    decoder_limits.max_image_height = Some(limits.max_height.min(MAX_EDGE));
    decoder_limits.max_alloc = Some(DECODER_ALLOC_LIMIT);
    reader.limits(decoder_limits.clone());

    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    check_decode_dimensions(width, height, limits)?;
    decoder_limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(decoder_limits)?;

    let orientation = decoder.orientation()?;
    let mut oriented = DynamicImage::ImageRgba8(DynamicImage::from_decoder(decoder)?.into_rgba8());
    if orientation != Orientation::NoTransforms {
        oriented.apply_orientation(orientation);
    }
    Ok(oriented.into_rgba8())
}

fn check_decode_dimensions(width: u32, height: u32, limits: Limits) -> Result<(), Error> {
    check_dimensions(width, height)?;
    if width > limits.max_width
        || height > limits.max_height
        || u64::from(width) * u64::from(height) > limits.max_pixels
    {
        return Err(Error::DimensionsTooLarge);
    }
    Ok(())
}

/// Check RIFF chunk bounds before the codec can allocate for EXIF. A lossy frame
/// can advertise different dimensions from its extended canvas, so check both.
fn check_webp(bytes: &[u8], limits: Limits) -> Result<(), Error> {
    let u32_le = |bytes: &[u8]| u32::from_le_bytes(bytes.try_into().unwrap());
    let header = bytes.get(..12).ok_or(Error::InvalidWebp)?;
    let end = 8 + u64::from(u32_le(&header[4..8]));
    if end < 12 || end > bytes.len() as u64 {
        return Err(Error::InvalidWebp);
    }

    // Give the codec the same chunk boundaries that we checked.
    if end != bytes.len() as u64 {
        return Err(Error::InvalidWebp);
    }
    let mut chunks = &bytes[12..];
    while !chunks.is_empty() {
        let header = chunks.get(..8).ok_or(Error::InvalidWebp)?;
        let length = u64::from(u32_le(&header[4..8]));
        let padded = length + (length % 2);
        if padded > chunks.len().saturating_sub(8) as u64 {
            return Err(Error::InvalidWebp);
        }
        let data = &chunks[8..8 + length as usize];
        match &header[..4] {
            b"ANIM" | b"ANMF" => return Err(Error::AnimatedWebp),
            b"VP8X" if data.len() != 10 => return Err(Error::InvalidWebp),
            b"VP8X" if data[0] & 0x02 != 0 => return Err(Error::AnimatedWebp),
            b"VP8 " => {
                let size = data.get(6..10).ok_or(Error::InvalidWebp)?;
                let width = u16::from_le_bytes([size[0], size[1]]) & 0x3fff;
                let height = u16::from_le_bytes([size[2], size[3]]) & 0x3fff;
                check_decode_dimensions(width.into(), height.into(), limits)?;
            }
            _ => {}
        }
        chunks = &chunks[8 + padded as usize..];
    }
    Ok(())
}

/// Encode a fresh, metadata-free PNG. RGB under zero alpha is cleared.
pub fn encode_png(image: &RgbaImage) -> Result<Vec<u8>, Error> {
    let (width, height) = image.dimensions();
    check_dimensions(width, height)?;
    let bytes_in_image = width as usize * height as usize * 4;
    let mut pixels = Cow::Borrowed(&image.as_raw()[..bytes_in_image]);
    let hidden_rgb = |pixel: &[u8; 4]| pixel[3] == 0 && *pixel != CLEAR.0;
    if pixels.as_chunks::<4>().0.iter().any(hidden_rgb) {
        for pixel in pixels
            .to_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .filter(|pixel| hidden_rgb(pixel))
        {
            *pixel = CLEAR.0;
        }
    }
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes).write_image(&pixels, width, height, ExtendedColorType::Rgba8)?;
    Ok(bytes)
}
