use image::{
    ExtendedColorType, ImageEncoder,
    codecs::{jpeg::JpegEncoder, png::PngEncoder, webp::WebPEncoder},
};

use super::*;

const BLACK: Rgba<u8> = Rgba([0, 0, 0, 255]);
const WHITE: Rgba<u8> = Rgba([255; 4]);

fn fixture(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| Rgba([(x * 19) as u8, (y * 81) as u8, 17, 255]))
}

fn exif(orientation: u8) -> Vec<u8> {
    vec![
        b'I',
        b'I',
        42,
        0,
        8,
        0,
        0,
        0,
        1,
        0,
        0x12,
        0x01,
        3,
        0,
        1,
        0,
        0,
        0,
        orientation,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
    ]
}

#[test]
fn blackout_matches_reference_and_is_idempotent() {
    let image = fixture(7, 5);
    for x in [-7, -1, 0, 2, 8, i32::MIN, i32::MAX] {
        for y in [-4, -1, 0, 3, 5, i32::MIN, i32::MAX] {
            for (width, height) in [(0, 7), (7, 0), (1, 1), (4, 2), (u32::MAX, u32::MAX)] {
                let masks = [Rect {
                    x,
                    y,
                    width,
                    height,
                }];
                let mut result = image.clone();
                redact(&mut result, &masks);
                for (col, row, pixel) in result.enumerate_pixels() {
                    let dx = i64::from(col) - i64::from(x);
                    let dy = i64::from(row) - i64::from(y);
                    let covered =
                        (0..i64::from(width)).contains(&dx) && (0..i64::from(height)).contains(&dy);
                    let expected = if covered {
                        BLACK
                    } else {
                        *image.get_pixel(col, row)
                    };
                    assert_eq!(*pixel, expected);
                }
                let expected = result.clone();
                redact(&mut result, &masks);
                assert_eq!(result, expected);
            }
        }
    }
}

#[test]
fn masked_source_values_cannot_affect_prepared_output() {
    let original = fixture(18, 12);
    let mask = Rect {
        x: 1,
        y: 2,
        width: 7,
        height: 7,
    };
    let mut different = original.clone();
    for x in 1..8 {
        for y in 2..9 {
            different.put_pixel(x, y, Rgba([255, 0, 255, 74]));
        }
    }
    let options = FrameOptions::default();
    let prepare_for_share = |image| {
        let prepared = prepare(image, &[mask], Some((12, 8)), Some(&options)).unwrap();
        encode_png(&prepared).unwrap()
    };
    assert_ne!(
        encode_png(&original).unwrap(),
        encode_png(&different).unwrap()
    );
    let bytes = prepare_for_share(original);
    assert_eq!(bytes, prepare_for_share(different));
    assert_eq!(
        decode(&bytes, Limits::default()).unwrap().dimensions(),
        (108, 104)
    );
}

#[test]
fn resize_fits_bounds_and_keeps_aspect_up_to_rounding() {
    for width in 1..=9 {
        for height in 1..=9 {
            let image = RgbaImage::from_pixel(width, height, Rgba([64, 118, 220, 179]));
            for mw in 1..=10 {
                for mh in 1..=10 {
                    let result = resize_to_fit(&image, mw, mh).unwrap();
                    let scale = (f64::from(mw) / f64::from(width))
                        .min(f64::from(mh) / f64::from(height))
                        .min(1.0);
                    assert_eq!(
                        result.dimensions(),
                        (
                            ((f64::from(width) * scale + 1e-10).round() as u32).max(1),
                            ((f64::from(height) * scale + 1e-10).round() as u32).max(1),
                        ),
                        "resize {width}x{height} to fit {mw}x{mh}"
                    );
                    assert!(result.pixels().all(|pixel| *pixel == image[(0, 0)]));
                }
            }
        }
    }
}

#[test]
fn resizing_transparency_does_not_bleed_hidden_rgb() {
    let mut image = RgbaImage::from_pixel(2, 1, Rgba([255, 0, 0, 0]));
    image.put_pixel(1, 0, Rgba([0, 0, 255, 255]));
    assert_eq!(
        resize_to_fit(&image, 1, 1).unwrap()[(0, 0)],
        Rgba([0, 0, 255, 128])
    );
}

#[test]
fn framing_is_opaque_with_gradient_rounding_and_falling_shadow() {
    let options = FrameOptions {
        padding: 5,
        corner_radius: 5,
        gradient_start: [210; 3],
        gradient_end: [150; 3],
        shadow: Some(Shadow {
            offset_y: 2,
            softness: 4,
            opacity: 128,
        }),
    };
    let image = RgbaImage::from_pixel(10, 10, WHITE);
    let framed = frame(&image, &options).unwrap();
    assert_eq!(framed.dimensions(), (20, 20));
    assert_eq!(framed[(0, 0)], Rgba([210, 210, 210, 255]));
    assert_eq!(framed[(19, 19)], Rgba([150, 150, 150, 255]));
    assert_eq!(framed[(10, 10)], WHITE);
    assert_ne!(framed[(5, 5)], WHITE);
    assert!(framed.pixels().all(|p| p[3] == 255));

    let bare = frame(
        &image,
        &FrameOptions {
            shadow: None,
            ..options
        },
    )
    .unwrap();
    let darkness = |y| bare[(10, y)][0] - framed[(10, y)][0];
    assert!(darkness(15) > darkness(17));
    assert!(darkness(17) > darkness(19));
}

#[test]
fn input_and_output_limits_are_checked() {
    let image = fixture(10, 6);
    let bytes = encode_png(&image).unwrap();
    let defaults = Limits::default();
    assert!(matches!(
        decode(
            &bytes,
            Limits {
                max_input_bytes: bytes.len() - 1,
                ..defaults
            }
        ),
        Err(Error::InputTooLarge)
    ));
    assert!(
        decode(
            &bytes,
            Limits {
                max_width: 9,
                ..defaults
            }
        )
        .is_err()
    );
    assert!(
        decode(
            &bytes,
            Limits {
                max_height: 5,
                ..defaults
            }
        )
        .is_err()
    );
    assert!(matches!(
        decode(
            &bytes,
            Limits {
                max_pixels: 59,
                ..defaults
            }
        ),
        Err(Error::DimensionsTooLarge)
    ));
    assert!(
        decode(
            &bytes,
            Limits {
                max_pixels: 60,
                ..defaults
            }
        )
        .is_ok()
    );
    assert!(matches!(
        decode(b"", defaults),
        Err(Error::UnsupportedFormat)
    ));

    let empty = RgbaImage::new(0, 1);
    assert!(encode_png(&empty).is_err());
    assert!(resize_to_fit(&image, 0, 2).is_err());
    assert!(matches!(
        prepare(empty, &[], None, None),
        Err(Error::InvalidDimensions)
    ));
    for padding in [4000, u32::MAX] {
        let options = FrameOptions {
            padding,
            ..FrameOptions::default()
        };
        assert!(matches!(
            frame(&image, &options),
            Err(Error::DimensionsTooLarge)
        ));
    }
}

#[test]
fn png_round_trip_follows_orientation_and_removes_metadata() {
    let mut image = fixture(4, 3);
    image.put_pixel(0, 2, Rgba([255, 56, 12, 0]));
    let mut bytes = Vec::new();
    let mut encoder = PngEncoder::new(&mut bytes);
    encoder.set_exif_metadata(exif(6)).unwrap();
    encoder
        .write_image(image.as_raw(), 4, 3, ExtendedColorType::Rgba8)
        .unwrap();
    assert!(bytes.windows(4).any(|window| window == b"eXIf"));
    let rotated = decode(&bytes, Limits::default()).unwrap();
    assert_eq!(rotated, image::imageops::rotate90(&image));

    let exported = encode_png(&rotated).unwrap();
    assert!(!exported.windows(4).any(|window| window == b"eXIf"));
    assert_eq!(&exported[..8], b"\x89PNG\r\n\x1a\n");
    let mut chunks = &exported[8..];
    while !chunks.is_empty() {
        let length = u32::from_be_bytes(chunks[..4].try_into().unwrap()) as usize;
        assert!(matches!(&chunks[4..8], b"IHDR" | b"IDAT" | b"IEND"));
        chunks = &chunks[12 + length..];
    }
    image.put_pixel(0, 2, CLEAR);
    assert_eq!(
        decode(&exported, Limits::default()).unwrap(),
        image::imageops::rotate90(&image)
    );
}

#[test]
fn png_ignores_unused_backing_buffer_bytes() {
    let image = RgbaImage::from_raw(1, 1, vec![1, 2, 3, 255, 42, 127, 32, 67]).unwrap();
    let bytes = encode_png(&image).unwrap();
    assert_eq!(
        decode(&bytes, Limits::default()).unwrap().into_raw(),
        [1, 2, 3, 255]
    );
}

#[test]
fn jpeg_and_webp_follow_exif_orientation() {
    let image = fixture(4, 3);
    let rgb = image::DynamicImage::ImageRgba8(image.clone()).into_rgb8();
    let mut jpeg = Vec::new();
    JpegEncoder::new(&mut jpeg)
        .write_image(rgb.as_raw(), 4, 3, ExtendedColorType::Rgb8)
        .unwrap();
    let plain_jpeg = decode(&jpeg, Limits::default()).unwrap();

    let mut oriented_jpeg = Vec::new();
    let mut encoder = JpegEncoder::new(&mut oriented_jpeg);
    encoder.set_exif_metadata(exif(8)).unwrap();
    encoder
        .write_image(rgb.as_raw(), 4, 3, ExtendedColorType::Rgb8)
        .unwrap();
    assert_eq!(
        decode(&oriented_jpeg, Limits::default()).unwrap(),
        image::imageops::rotate270(&plain_jpeg),
    );

    let mut webp = Vec::new();
    let mut encoder = WebPEncoder::new_lossless(&mut webp);
    encoder.set_exif_metadata(exif(6)).unwrap();
    encoder
        .write_image(image.as_raw(), 4, 3, ExtendedColorType::Rgba8)
        .unwrap();
    assert_eq!(
        decode(&webp, Limits::default()).unwrap(),
        image::imageops::rotate90(&image),
    );
    assert!(decode(&webp[..webp.len() - 1], Limits::default()).is_err());
}

#[test]
fn palette_orders_alpha_weights_and_chooses_readable_foregrounds() {
    let mut image = RgbaImage::from_pixel(10, 1, Rgba([255, 0, 0, 0]));
    image.put_pixel(0, 0, Rgba([245, 247, 244, 255]));
    image.put_pixel(1, 0, Rgba([240, 240, 240, 127]));
    image.put_pixel(2, 0, Rgba([8, 8, 16, 255]));
    image.put_pixel(3, 0, Rgba([8, 8, 16, 64]));
    assert_eq!(
        palette(&image, usize::MAX),
        vec![
            Swatch {
                rgb: [243, 245, 243],
                foreground: [0; 3]
            },
            Swatch {
                rgb: [8, 8, 16],
                foreground: [255; 3]
            },
        ],
    );
    assert!(palette(&image, 0).is_empty());
    assert!(palette(&RgbaImage::from_pixel(1, 1, Rgba([255, 0, 0, 0])), 3).is_empty());
    assert_eq!(palette(&image, 1), palette(&image, 2)[..1]);

    let tie = RgbaImage::from_raw(2, 1, vec![255, 255, 255, 255, 0, 0, 0, 255]).unwrap();
    assert_eq!(palette(&tie, 1)[0].rgb, [0; 3]);
    assert!((contrast_ratio([255; 3], [0; 3]) - 21.0).abs() < 1e-12);
    let last_gray = [118; 3];
    assert!((contrast_ratio(last_gray, [255; 3]) - 4.5422).abs() < 0.0001);
    assert_eq!(contrast_ratio(last_gray, last_gray), 1.0);
    assert_eq!(
        contrast_ratio(last_gray, [0; 3]),
        contrast_ratio([0; 3], last_gray)
    );
}
