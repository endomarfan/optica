//! Lightweight content analysis for strategy selection (TinyPNG-style branching).

use image::{DynamicImage, GenericImageView, Rgba};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContentKind {
    /// Photos / gradients / noisy camera images — lossy photo codecs win.
    Photo,
    /// Flat UI / logos / few colors — prefer lossless or high quality.
    Graphic,
}

#[derive(Debug, Clone)]
pub(crate) struct ContentProfile {
    #[allow(dead_code)]
    pub width: u32,
    #[allow(dead_code)]
    pub height: u32,
    pub has_alpha: bool,
    /// Estimated distinct RGBA colors (sampled on large images).
    pub unique_colors: u32,
    pub kind: ContentKind,
    /// Mean channel-spread saturation on the sample (0–~510). Skin/sky photos ~40–120.
    pub mean_saturation: f32,
    /// Fraction of sampled pixels with noticeable chroma (sat > 24).
    pub chroma_fraction: f32,
}

impl ContentProfile {
    pub fn analyze(image: &DynamicImage) -> Self {
        let (width, height) = image.dimensions();
        let rgba = image.to_rgba8();
        let has_alpha = image.color().has_alpha() && has_meaningful_alpha(&rgba);

        let total = (width as u64).saturating_mul(height as u64).max(1);
        // Sample up to ~48k pixels for large images.
        let step = ((total / 48_000).max(1) as u32).max(1);

        let mut set = std::collections::HashSet::with_capacity(4096);
        let mut i = 0u32;
        let mut sat_sum = 0.0f64;
        let mut sat_n = 0.0f64;
        let mut chroma_n = 0.0f64;

        for p in rgba.pixels() {
            if i % step == 0 {
                let key = if has_alpha {
                    (p[0], p[1], p[2], p[3])
                } else {
                    (p[0], p[1], p[2], 255)
                };
                set.insert(key);

                let sat = channel_sat(p[0], p[1], p[2]);
                sat_sum += sat;
                sat_n += 1.0;
                if sat > 24.0 {
                    chroma_n += 1.0;
                }

                if set.len() > 32_000 {
                    break; // enough to classify as photo
                }
            }
            i = i.wrapping_add(1);
        }

        let unique_colors = set.len() as u32;
        let pixels = total as f64;
        let uniqueness = unique_colors as f64 / pixels.min(48_000.0);

        let mean_saturation = if sat_n > 0.0 {
            (sat_sum / sat_n) as f32
        } else {
            0.0
        };
        let chroma_fraction = if sat_n > 0.0 {
            (chroma_n / sat_n) as f32
        } else {
            0.0
        };

        // Few colors → graphic; many unique → photo.
        // Mid band (≤512 colors, low uniqueness) is ambiguous: large photos with
        // smooth gradients can look “few-color” after sampling — do **not** treat
        // vivid/chromatic images as Graphic (imagequant would kill the colors).
        let kind = classify_kind(unique_colors, uniqueness, mean_saturation, chroma_fraction);

        Self {
            width,
            height,
            has_alpha,
            unique_colors,
            kind,
            mean_saturation,
            chroma_fraction,
        }
    }

    /// Photo defaults when content-aware analysis is disabled.
    pub fn assume_photo(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            has_alpha: false,
            unique_colors: u32::MAX,
            kind: ContentKind::Photo,
            mean_saturation: 0.0,
            chroma_fraction: 0.0,
        }
    }

    /// Photos with vivid skin/sky/foliage — protect chroma (subsampling + smart gate).
    pub fn is_color_critical(&self) -> bool {
        matches!(self.kind, ContentKind::Photo)
            && (self.mean_saturation >= 36.0 || self.chroma_fraction >= 0.28)
    }
}

/// Channel-spread saturation proxy: `|R−G| + |G−B| + |R−B|` (0–~510).
pub(crate) fn channel_sat(r: u8, g: u8, b: u8) -> f64 {
    let r = r as f64;
    let g = g as f64;
    let b = b as f64;
    (r - g).abs() + (g - b).abs() + (r - b).abs()
}

/// Content kind for codec branching (PNG quantize, JPEG chroma, smart gates).
fn classify_kind(
    unique_colors: u32,
    uniqueness: f64,
    mean_saturation: f32,
    chroma_fraction: f32,
) -> ContentKind {
    // Flat UI / logos: tiny palette.
    if unique_colors <= 64 {
        return ContentKind::Graphic;
    }
    // Mid palette + low uniqueness: often UI *or* sampled photo gradients.
    if unique_colors <= 512 && uniqueness < 0.35 {
        // Vivid / colorful → treat as photo (protect from palette quantize).
        if mean_saturation >= 40.0 || chroma_fraction >= 0.25 {
            return ContentKind::Photo;
        }
        return ContentKind::Graphic;
    }
    ContentKind::Photo
}

fn has_meaningful_alpha(rgba: &image::RgbaImage) -> bool {
    rgba.pixels().any(|p: &Rgba<u8>| p[3] < 250)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    #[test]
    fn grey_photo_not_color_critical() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(64, 64, |x, y| {
            let v = ((x + y) % 40 + 80) as u8;
            Rgb([v, v, v])
        }));
        let p = ContentProfile::analyze(&img);
        assert!(!p.is_color_critical(), "mean_sat={}", p.mean_saturation);
    }

    #[test]
    fn vivid_photo_is_color_critical() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(64, 64, |x, y| {
            // Varied saturated pixels → photo classification + high chroma.
            let r = 40 + (x * 3) as u8;
            let g = 180u8.wrapping_sub((y * 2) as u8);
            let b = 60 + (x ^ y) as u8;
            Rgb([r, g, b])
        }));
        let p = ContentProfile::analyze(&img);
        assert_eq!(p.kind, ContentKind::Photo);
        assert!(
            p.is_color_critical(),
            "mean_sat={} chroma_frac={}",
            p.mean_saturation,
            p.chroma_fraction
        );
    }

    #[test]
    fn assume_photo_is_not_color_critical() {
        let p = ContentProfile::assume_photo(100, 100);
        assert_eq!(p.kind, ContentKind::Photo);
        assert!(!p.is_color_critical());
    }

    #[test]
    fn vivid_mid_palette_is_photo_not_graphic() {
        // Few unique colors but high chroma (gradient photo / poster) must stay Photo
        // so PNG path does not run imagequant.
        assert_eq!(classify_kind(394, 0.008, 280.0, 1.0), ContentKind::Photo);
        // Flat-ish UI mid palette stays Graphic.
        assert_eq!(classify_kind(200, 0.01, 10.0, 0.05), ContentKind::Graphic);
        assert_eq!(classify_kind(8, 0.001, 200.0, 1.0), ContentKind::Graphic);
    }
}
