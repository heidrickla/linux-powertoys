use image::{Rgba, Rgba32FImage, imageops};

use crate::{CLEAR, Error, RgbaImage, check_dimensions, color::linear_channel};

/// A soft black drop shadow measured in output pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shadow {
    pub offset_y: i32,
    /// The distance over which the shadow falls off outside the rounded image.
    pub softness: u32,
    pub opacity: u8,
}

/// An opaque diagonal gradient, equal padding, and optional rounded corners and shadow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameOptions {
    pub padding: u32,
    pub corner_radius: u32,
    pub gradient_start: [u8; 3],
    pub gradient_end: [u8; 3],
    pub shadow: Option<Shadow>,
}

impl Default for FrameOptions {
    fn default() -> Self {
        Self {
            padding: 48,
            corner_radius: 16,
            gradient_start: [43, 49, 85],
            gradient_end: [16, 23, 43],
            shadow: Some(Shadow {
                offset_y: 9,
                softness: 24,
                opacity: 110,
            }),
        }
    }
}

/// Downscale to fit a bounding box without stretching or upscaling.
/// An axis rounds to the nearest whole pixel with a minimum of one.
pub fn resize_to_fit(
    image: &RgbaImage,
    max_width: u32,
    max_height: u32,
) -> Result<RgbaImage, Error> {
    let (width, height) = image.dimensions();
    check_dimensions(width, height)?;
    let (bound_width, bound_height) = (max_width.min(width), max_height.min(height));
    if bound_width == 0 || bound_height == 0 {
        return Err(Error::InvalidDimensions);
    }
    if (width, height) == (bound_width, bound_height) {
        return Ok(image.clone());
    }

    let (w, h) = (u64::from(width), u64::from(height));
    let (bw, bh) = (u64::from(bound_width), u64::from(bound_height));
    let (fit_width, fit_height) = if bw * h <= bh * w {
        (bw, ((bw * h + w / 2) / w).max(1))
    } else {
        (((bh * w + h / 2) / h).max(1), bh)
    };

    // Premultiplication prevents RGB under transparent pixels from affecting visible edges.
    let linear: [f32; 256] = std::array::from_fn(|i| linear_channel(i as u8) as f32);
    let premultiplied = Rgba32FImage::from_fn(width, height, |x, y| {
        let [r, g, b, a] = image.get_pixel(x, y).0;
        let alpha = f32::from(a) / 255.0;
        Rgba([
            linear[r as usize] * alpha,
            linear[g as usize] * alpha,
            linear[b as usize] * alpha,
            alpha,
        ])
    });
    let resized = imageops::resize(
        &premultiplied,
        fit_width as u32,
        fit_height as u32,
        imageops::FilterType::Triangle,
    );
    Ok(RgbaImage::from_fn(
        resized.width(),
        resized.height(),
        |x, y| {
            let [r, g, b, alpha] = resized.get_pixel(x, y).0;
            let a = byte(alpha * 255.0);
            if a == 0 {
                return CLEAR;
            }
            let srgb = |channel: f32| {
                let linear = (channel / alpha).clamp(0.0, 1.0);
                let encoded = if linear <= 0.0031308 {
                    12.92 * linear
                } else {
                    1.055 * linear.powf(1.0 / 2.4) - 0.055
                };
                byte(255.0 * encoded)
            };
            Rgba([srgb(r), srgb(g), srgb(b), a])
        },
    ))
}

/// Composite an image over the frame. Padding sets the canvas bounds, so a
/// shadow can be clipped. The radius clamps to half the shorter image edge.
pub fn frame(image: &RgbaImage, options: &FrameOptions) -> Result<RgbaImage, Error> {
    let (width, height) = image.dimensions();
    check_dimensions(width, height)?;
    let extra = options
        .padding
        .checked_mul(2)
        .ok_or(Error::DimensionsTooLarge)?;
    let out_width = width.checked_add(extra).ok_or(Error::DimensionsTooLarge)?;
    let out_height = height.checked_add(extra).ok_or(Error::DimensionsTooLarge)?;
    check_dimensions(out_width, out_height)?;

    let radius = (options.corner_radius as f32).min(width.min(height) as f32 / 2.0);
    let half_width = width as f32 / 2.0;
    let half_height = height as f32 / 2.0;
    let center_x = options.padding as f32 + half_width;
    let center_y = options.padding as f32 + half_height;
    let gradient_span = (out_width + out_height - 2).max(1) as f32;

    Ok(RgbaImage::from_fn(out_width, out_height, |x, y| {
        let dx = x as f32 + 0.5 - center_x;
        let dy = y as f32 + 0.5 - center_y;
        let t = (x + y) as f32 / gradient_span;
        let shadow = options.shadow.map_or(0.0, |shadow| {
            let distance = rounded_distance(
                dx,
                dy - shadow.offset_y as f32,
                half_width,
                half_height,
                radius,
            );
            let spread = (shadow.softness as f32).max(0.5);
            let falloff = (1.0 - distance / spread).clamp(0.0, 1.0);
            (falloff * falloff * (3.0 - 2.0 * falloff)) * (f32::from(shadow.opacity) / 255.0)
        });
        let background: [f32; 3] = std::array::from_fn(|channel| {
            let start = f32::from(options.gradient_start[channel]);
            let end = f32::from(options.gradient_end[channel]);
            (start + (end - start) * t) * (1.0 - shadow)
        });
        let source = x
            .checked_sub(options.padding)
            .zip(y.checked_sub(options.padding))
            .and_then(|(x, y)| image.get_pixel_checked(x, y));
        let rgb: [u8; 3] = match source {
            Some(pixel) => {
                let distance = rounded_distance(dx, dy, half_width, half_height, radius);
                let alpha = (0.5 - distance).clamp(0.0, 1.0) * f32::from(pixel[3]) / 255.0;
                std::array::from_fn(|channel| {
                    byte(
                        background[channel]
                            + (f32::from(pixel[channel]) - background[channel]) * alpha,
                    )
                })
            }
            None => background.map(byte),
        };
        Rgba([rgb[0], rgb[1], rgb[2], 255])
    }))
}

fn rounded_distance(x: f32, y: f32, half_width: f32, half_height: f32, radius: f32) -> f32 {
    let x = x.abs() - (half_width - radius);
    let y = y.abs() - (half_height - radius);
    let outside = x.max(0.0).hypot(y.max(0.0));
    outside + x.max(y).min(0.0) - radius
}

fn byte(value: f32) -> u8 {
    value.round() as u8
}
