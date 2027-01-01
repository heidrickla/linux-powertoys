//! Local screenshot tools operating on oriented, 8-bit RGBA pixels.
//!
//! Use [`prepare`] to apply privacy masks in source-image coordinates before
//! resizing or framing. Encode its result with [`encode_png`] for sharing.

mod codec;
mod color;
mod framing;

use std::fmt;

pub use codec::{Limits, decode, encode_png};
pub use color::{Swatch, contrast_ratio, palette};
pub use framing::{FrameOptions, Shadow, frame, resize_to_fit};
pub use image::RgbaImage;

use image::Rgba;

const MAX_EDGE: u32 = 8192;
const MAX_PIXELS: u64 = 16 * 1024 * 1024;

#[derive(Debug)]
pub enum Error {
    InputTooLarge,
    InvalidDimensions,
    DimensionsTooLarge,
    UnsupportedFormat,
    AnimatedWebp,
    InvalidWebp,
    Codec(image::ImageError),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLarge => {
                formatter.write_str("encoded image exceeds the input byte limit")
            }
            Self::InvalidDimensions => formatter.write_str("image dimensions must be nonzero"),
            Self::DimensionsTooLarge => {
                formatter.write_str("image dimensions exceed the pixel limit")
            }
            Self::UnsupportedFormat => formatter.write_str("expected a PNG, JPEG, or WebP image"),
            Self::AnimatedWebp => formatter.write_str("animated WebP is unsupported"),
            Self::InvalidWebp => formatter.write_str("invalid WebP container or frame dimensions"),
            Self::Codec(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Codec(error) => Some(error),
            _ => None,
        }
    }
}

impl From<image::ImageError> for Error {
    fn from(error: image::ImageError) -> Self {
        Self::Codec(error)
    }
}

fn check_dimensions(width: u32, height: u32) -> Result<(), Error> {
    if width == 0 || height == 0 {
        return Err(Error::InvalidDimensions);
    }
    if width > MAX_EDGE || height > MAX_EDGE || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(Error::DimensionsTooLarge);
    }
    Ok(())
}

/// A half-open source-image pixel rectangle, with its origin at the top left.
/// Coordinates refer to the oriented image returned by [`decode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Overwrite clipped rectangles with fully opaque black, including their alpha.
pub fn redact(image: &mut RgbaImage, masks: &[Rect]) {
    let stride = image.width() as usize * 4;
    if stride == 0 {
        return;
    }
    for mask in masks {
        let clip = |start: i32, length: u32, bound: u32| {
            let start = i64::from(start);
            let end = start + i64::from(length);
            start.clamp(0, i64::from(bound)) as usize..end.clamp(0, i64::from(bound)) as usize
        };
        let cols = clip(mask.x, mask.width, image.width());
        let rows = clip(mask.y, mask.height, image.height());
        for y in rows {
            let row = &mut image.as_mut()[y * stride + 4 * cols.start..y * stride + 4 * cols.end];
            row.as_chunks_mut::<4>().0.fill([0, 0, 0, 255]);
        }
    }
}

/// Flatten privacy masks, then optionally resize the screenshot and frame it.
/// The fit dimensions apply to the screenshot inside the frame.
pub fn prepare(
    mut image: RgbaImage,
    masks: &[Rect],
    fit: Option<(u32, u32)>,
    framing: Option<&FrameOptions>,
) -> Result<RgbaImage, Error> {
    check_dimensions(image.width(), image.height())?;
    redact(&mut image, masks);
    if let Some((width, height)) = fit {
        image = resize_to_fit(&image, width, height)?;
    }
    if let Some(options) = framing {
        image = frame(&image, options)?;
    }
    Ok(image)
}

const CLEAR: Rgba<u8> = Rgba([0, 0, 0, 0]);

#[cfg(test)]
mod tests;
