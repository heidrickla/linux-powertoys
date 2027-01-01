use crate::RgbaImage;

const BITS_PER_CHANNEL: u8 = 5;
const BUCKETS: usize = 1 << (3 * BITS_PER_CHANNEL);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swatch {
    pub rgb: [u8; 3],
    /// The black or white foreground with the higher WCAG contrast ratio.
    pub foreground: [u8; 3],
}

#[derive(Clone, Copy, Default)]
struct Bucket {
    red: u64,
    green: u64,
    blue: u64,
    weight: u64,
}

/// Extract up to `count` dominant colors in descending alpha-weighted frequency.
/// Colors in each 5-bit RGB bin are averaged. Fully transparent pixels are omitted.
/// Equal weights are ordered by their RGB bin, ascending.
pub fn palette(image: &RgbaImage, count: usize) -> Vec<Swatch> {
    if count == 0 || image.is_empty() {
        return Vec::new();
    }
    let mut buckets = vec![Bucket::default(); BUCKETS];
    for pixel in image.pixels() {
        let [r, g, b, a] = pixel.0;
        if a == 0 {
            continue;
        }
        let bin = |channel: u8| usize::from(channel >> (8 - BITS_PER_CHANNEL));
        let index = (bin(r) << (2 * BITS_PER_CHANNEL)) | (bin(g) << BITS_PER_CHANNEL) | bin(b);
        let bucket = &mut buckets[index];
        let alpha = u64::from(a);
        bucket.red += u64::from(r) * alpha;
        bucket.green += u64::from(g) * alpha;
        bucket.blue += u64::from(b) * alpha;
        bucket.weight += alpha;
    }
    let mut occupied = buckets
        .into_iter()
        .enumerate()
        .filter(|(_, bucket)| bucket.weight > 0)
        .collect::<Vec<_>>();
    occupied.sort_unstable_by_key(|(index, bucket)| (std::cmp::Reverse(bucket.weight), *index));

    occupied
        .into_iter()
        .take(count)
        .map(|(_, bucket)| {
            let average = |sum| ((sum + bucket.weight / 2) / bucket.weight) as u8;
            let rgb = [
                average(bucket.red),
                average(bucket.green),
                average(bucket.blue),
            ];
            let foreground = if contrast_ratio(rgb, [0; 3]) >= contrast_ratio(rgb, [255; 3]) {
                [0; 3]
            } else {
                [255; 3]
            };
            Swatch { rgb, foreground }
        })
        .collect()
}

/// WCAG contrast ratio between two opaque sRGB colors, from 1 to 21.
pub fn contrast_ratio(first: [u8; 3], second: [u8; 3]) -> f64 {
    let [first, second] = [first, second].map(relative_luminance);
    (first.max(second) + 0.05) / (first.min(second) + 0.05)
}

fn relative_luminance(color: [u8; 3]) -> f64 {
    let [r, g, b] = color.map(linear_channel);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub(crate) fn linear_channel(channel: u8) -> f64 {
    let encoded = f64::from(channel) / 255.0;
    if encoded <= 0.04045 {
        encoded / 12.92
    } else {
        ((encoded + 0.055) / 1.055).powf(2.4)
    }
}
